//! What in a reply's plain text is a link (markdownview.link_paths, _BARE_URL): a web address, and a path that names
//! a file or folder that exists (src/app.py:42, ./x, ~/notes, /etc/hosts), relative to the chat's folder; and where a
//! [link](target) to a file points. Any head draws the links; this says where they are and what they open.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use regex::Regex;

/// Where a link is in text (byte range) and what it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Web(String),
    /// A file or folder, absolute, and the line named after it (:42).
    File { path: PathBuf, line: Option<u32> },
}

impl Target {
    /// As a link's href: a web address as it is; a file as its path, :line after it (what a terminal or an editor
    /// takes, as Python's file_href).
    pub fn href(&self) -> String {
        match self {
            Target::Web(url) => url.clone(),
            Target::File { path, line } => {
                let path = path.to_string_lossy();
                format!("{FILE}{}", line.map_or_else(|| path.to_string(), |l| format!("{path}:{l}")))
            }
        }
    }
}

/// A file link's scheme, as made here: only these are opened as files (a [link](/x) to nothing stays a link).
pub const FILE: &str = "baude-file:";

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:https?|file)://[^\s<>()\[\]`*\x00]+[^\s<>()\[\]`*.,;:!?'"\x00]"#).unwrap()
});
// (markdownview._PATH without its lookarounds, which this regex has none of: checked by hand, `bounded`)
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"((?:~|\.{1,2})?/(?:[\w.@+-]+/)*[\w.@+-]*",
        r"|(?:[\w.@+-]+/)*[\w@+-][\w.@+-]*\.[A-Za-z0-9]{1,8}",
        r"|(?:[\w.@+-]+/)+(?:[\w@+-][\w.@+-]*)?",
        r")(?::(\d+)(?::\d+)?)?"
    ))
    .unwrap()
});

/// Seconds a path's answer is used for before it's looked at again (streaming draws a reply again and again).
const EXISTS_FOR: Duration = Duration::from_secs(2);

fn exists(path: &Path) -> bool {
    static SEEN: LazyLock<Mutex<HashMap<PathBuf, (Instant, bool)>>> = LazyLock::new(Mutex::default);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((when, ok)) = seen.get(path)
        && when.elapsed() < EXISTS_FOR
    {
        return *ok;
    }
    if seen.len() > 4096 {
        seen.clear();
    }
    let ok = path.exists();
    seen.insert(path.to_owned(), (Instant::now(), ok));
    ok
}

/// raw (as written: ~/x, ./x, x/y.rs) as an absolute path, against base (the chat's folder).
fn absolute(raw: &str, base: &Path) -> PathBuf {
    let path = match raw.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None if raw == "~" => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(),
        None => PathBuf::from(raw),
    };
    let joined = if path.is_absolute() { path } else { base.join(path) };
    // (. and .. taken out, as os.path.normpath)
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The web addresses in text, in order.
pub fn find_web(text: &str) -> Vec<Found> {
    URL.find_iter(text)
        .filter(|m| !text[..m.start()].ends_with(|c: char| c.is_alphanumeric() || c == '/'))
        .map(|m| Found { start: m.start(), end: m.end(), target: Target::Web(m.as_str().to_owned()) })
        .collect()
}

/// The links in text, in order, not overlapping: web addresses, and paths that exist (base: the chat's folder).
pub fn find(text: &str, base: &Path) -> Vec<Found> {
    let mut found: Vec<Found> = URL
        .find_iter(text)
        .filter(|m| !text[..m.start()].ends_with(|c: char| c.is_alphanumeric() || c == '/'))
        .map(|m| Found { start: m.start(), end: m.end(), target: Target::Web(m.as_str().to_owned()) })
        .collect();
    for caps in PATH.captures_iter(text) {
        let (Some(whole), Some(raw)) = (caps.get(0), caps.get(1)) else { continue };
        let before = text[..whole.start()].chars().next_back();
        let after = text[whole.end()..].chars().next();
        // (not inside a word, an address or another path; nor running on into one)
        let bounded = !before.is_some_and(|c| c.is_alphanumeric() || "_/.:~@-".contains(c))
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '/');
        if !bounded || raw.as_str().len() < 3 || found.iter().any(|f| f.start < whole.end() && whole.start() < f.end) {
            continue;
        }
        let path = absolute(raw.as_str(), base);
        if exists(&path) {
            let line = caps.get(2).and_then(|l| l.as_str().parse().ok());
            found.push(Found { start: whole.start(), end: whole.end(), target: Target::File { path, line } });
        }
    }
    found.sort_by_key(|f| f.start);
    found
}

/// Where a [link](target) points, if at a file or folder that exists (markdownview.resolve_link): relative to base,
/// a :12 or #L12 after it its line; None for a web address.
pub fn resolve_link(target: &str, base: &Path) -> Option<(PathBuf, Option<u32>)> {
    if target.trim().is_empty() || target == "." || (target.contains("://") && !target.starts_with("file://")) {
        return None;
    }
    let written = target.strip_prefix("file://").unwrap_or(target);
    let (written, line) = match written.rsplit_once("#L").or_else(|| written.rsplit_once(':')) {
        Some((path, n)) if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() => (path, n.parse().ok()),
        _ => (written, None),
    };
    let path = absolute(written, base);
    exists(&path).then_some((path, line))
}

/// A file link's href taken apart again: its path and line (the label's link handler's).
pub fn parse_href(href: &str) -> Option<(PathBuf, Option<u32>)> {
    let href = href.strip_prefix(FILE)?;
    match href.rsplit_once(':') {
        Some((path, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => Some((PathBuf::from(path), n.parse().ok())),
        _ => Some((PathBuf::from(href), None)),
    }
}

/// How to open path at line in the person's editor (markdownview.editor_command): template (settings.json's
/// "editor", with {path} and {line}), else $VISUAL or $EDITOR if it's a graphical editor, else VS Code if it's
/// installed (it can go to a line); None: the desktop's own app for the file.
pub fn editor_command(template: Option<&str>, path: &str, line: Option<u32>) -> Option<Vec<String>> {
    if let Some(template) = template.filter(|t| !t.trim().is_empty()) {
        let line = line.unwrap_or(1).to_string();
        return Some(template.split_whitespace().map(|a| a.replace("{path}", path).replace("{line}", &line)).collect());
    }
    const GUI: [&str; 10] = ["code", "codium", "cursor", "zed", "subl", "gedit", "gnome-text-editor", "kate", "kwrite", "geany"];
    for var in ["VISUAL", "EDITOR"] {
        let cmd: Vec<String> = std::env::var(var).unwrap_or_default().split_whitespace().map(str::to_owned).collect();
        if cmd.first().is_some_and(|c| GUI.contains(&c.rsplit('/').next().unwrap_or(c))) {
            return Some(editor_args(cmd, path, line));
        }
    }
    let on_path = |name: &str| {
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
    };
    on_path("code").then(|| editor_args(vec!["code".into()], path, line))
}

fn editor_args(mut cmd: Vec<String>, path: &str, line: Option<u32>) -> Vec<String> {
    let name = cmd[0].rsplit('/').next().unwrap_or(&cmd[0]).to_owned();
    match line {
        None => cmd.push(path.into()),
        Some(l) if ["code", "codium", "cursor"].contains(&name.as_str()) => cmd.extend(["-g".into(), format!("{path}:{l}")]),
        Some(l) if ["zed", "subl"].contains(&name.as_str()) => cmd.push(format!("{path}:{l}")),
        Some(l) => cmd.extend([format!("+{l}"), path.into()]),
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_that_exist_and_addresses_are_links() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/app.rs"), "").unwrap();
        let text = "See src/app.rs:42 and src/nope.rs, and https://example.com/x. Not foo.bar/src/app.rs either.";
        let found = find(text, dir.path());
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(&text[found[0].start..found[0].end], "src/app.rs:42");
        assert_eq!(found[0].target, Target::File { path: dir.path().join("src/app.rs"), line: Some(42) });
        assert_eq!(found[1].target, Target::Web("https://example.com/x".into()));
        assert_eq!(found[0].target.href(), format!("baude-file:{}:42", dir.path().join("src/app.rs").display()));
        assert_eq!(parse_href("/etc/hosts"), None, "only links made here are files");
        assert_eq!(parse_href(&found[0].target.href()), Some((dir.path().join("src/app.rs"), Some(42))));
        assert_eq!(resolve_link("src/app.rs#L7", dir.path()), Some((dir.path().join("src/app.rs"), Some(7))));
        assert_eq!(resolve_link("https://x.y", dir.path()), None);
        assert_eq!(
            editor_command(Some("myed --at {line} {path}"), "/a/b.rs", Some(3)),
            Some(vec!["myed".into(), "--at".into(), "3".into(), "/a/b.rs".into()])
        );
        assert_eq!(editor_args(vec!["code".into()], "/a", Some(2)), ["code", "-g", "/a:2"]);
    }
}

/// Whether a picture a reply names on the web may be fetched (any head): an http(s) address whose host isn't this
/// machine or the local network's (loopback, private, link-local), with no login in it. A reply's text can come from
/// anywhere, and fetching what it names mustn't reach into the machine or its network.
pub fn web_image_ok(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || url.chars().any(|c| c.is_control() || c == ' ') {
        return false;
    }
    // (the host without its port; an IPv6 one in brackets)
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.rsplit_once(':').map_or(authority, |(h, _)| h),
    }
    .trim_end_matches('.')
    .to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return false;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast()
                || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            let seg = ip.segments()[0];
            !(ip.is_loopback() || ip.is_unspecified() || (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80)
        }
        Err(_) => true,
    }
}

#[cfg(test)]
mod web_image_tests {
    #[test]
    fn only_the_web_s_pictures_are_fetched() {
        use super::web_image_ok as ok;
        assert!(ok("https://avatars.githubusercontent.com/u/1?s=64"));
        assert!(ok("http://example.com/a.png"));
        for bad in [
            "file:///etc/passwd",
            "http://localhost:8080/x",
            "http://127.0.0.1/x",
            "http://10.0.0.5/x",
            "http://192.168.1.1/x",
            "http://169.254.169.254/latest",
            "http://[::1]/x",
            "https://user:pw@example.com/x",
            "http://printer.local/x",
            "reports",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }
}
