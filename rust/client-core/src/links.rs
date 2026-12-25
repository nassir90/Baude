//! What in a reply's plain text is a link: a web address, and a path that names
//! a file or folder that exists (src/app.py:42, ./x, ~/notes, /etc/hosts), relative to the chat's folder; and where a
//! [link](target) to a file points. Any head draws the links; this says where they are and what they open.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use regex::Regex;

static KEPT_IN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From here on this app opens nothing in another program (a picture run, --snapshot): what would start one, or hand
/// one something, asks kept_in first.
pub fn keep_in() {
    KEPT_IN.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Why nothing's opened in another program, if it isn't to be (keep_in).
pub fn kept_in() -> Option<&'static str> {
    KEPT_IN.load(std::sync::atomic::Ordering::Relaxed).then_some("a --snapshot run opens nothing in other programs")
}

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
    /// takes).
    pub fn href(&self) -> String {
        match self {
            Target::Web(url) => url.clone(),
            Target::File { path, line } => format!("{FILE}{}", path_at_line(path, *line)),
        }
    }
}

/// A file reference as copied from a reply, without the internal URL scheme.
pub fn path_at_line(path: &Path, line: Option<u32>) -> String {
    match line {
        Some(n) => format!("{}:{n}", path.display()),
        None => path.to_string_lossy().into_owned(),
    }
}

/// A file link's scheme, as made here: only these are opened as files (a [link](/x) to nothing stays a link).
pub const FILE: &str = "baude-file:";

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:https?|file)://[^\s<>()\[\]`*\x00]+[^\s<>()\[\]`*.,;:!?'"\x00]"#).unwrap()
});
// (no lookarounds in this regex: what's round a match is checked by hand, `bounded`)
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
    if let Some((when, ok)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(path).copied()
        && when.elapsed() < EXISTS_FOR
    {
        return ok;
    }
    // A slow filesystem must not hold up cache hits in other chats.
    let ok = path.exists();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() > 4096 {
        seen.clear();
    }
    seen.insert(path.to_owned(), (Instant::now(), ok));
    ok
}

/// This machine's home folder.
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// raw (as written: ~/x, ./x, x/y.rs) as an absolute path, against base (the chat's folder).
fn absolute(raw: &str, base: &Path) -> PathBuf {
    absolute_on(raw, Some(base), Some(&home())).unwrap_or_default()
}

/// raw as an absolute path on a host, against base (the chat's folder there) and that host's home; None where it needs
/// one that isn't known.
pub fn absolute_on(raw: &str, base: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let joined = match raw.strip_prefix("~/") {
        Some(rest) => home?.join(rest),
        None if raw == "~" => home?.to_path_buf(),
        None if Path::new(raw).is_absolute() => PathBuf::from(raw),
        None => base?.join(raw),
    };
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
    Some(out)
}

/// What a link's right-click menu copies (markdownview.link_copied): where it goes, whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Copied {
    Link(String),
    /// A file's path, with :line after it.
    Path(String),
    Name(String),
}

impl Copied {
    /// The menu's words for it: Copy Link, Copy Path or Copy Name.
    pub fn label(&self) -> String {
        crate::copy::say(
            match self {
                Self::Link(_) => "tabs.copy_link",
                Self::Path(_) => "code_view.copy_path",
                Self::Name(_) => "references.copy_name",
            },
            &[],
        )
    }

    /// The web page it is, if it's one a browser opens.
    pub fn web(&self) -> Option<&str> {
        let Self::Link(url) = self else { return None };
        let (scheme, rest) = url.split_once("://")?;
        (["http", "https"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) && !rest.is_empty()).then_some(url)
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Link(text) | Self::Path(text) | Self::Name(text) => text,
        }
    }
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
    verified(candidates(text, base))
}

/// Parse without touching the filesystem. File targets must be verified before
/// rendering or registering them as links.
pub fn candidates(text: &str, base: &Path) -> Vec<Found> {
    find_where(text, |raw| Some(absolute(raw, base)))
}

/// The same for a chat on another host: its folder there and that host's home (what needs one that isn't known is left
/// out). Whether they're there is asked of the host (host_files::there).
pub fn candidates_on(text: &str, base: Option<&Path>, home: Option<&Path>) -> Vec<Found> {
    find_where(text, |raw| absolute_on(raw, base, home))
}

/// The blocking part of finding local links. Run on a worker for interactive views.
pub fn verified(mut links: Vec<Found>) -> Vec<Found> {
    links.retain(|link| match &link.target {
        Target::Web(_) => true,
        Target::File { path, .. } => exists(path),
    });
    links
}

/// The links in a chat on another host's text: web addresses, and the HTML pages it names (absolute, or relative to
/// base, its folder there): what can be opened from here, its files not being this machine's to look for
/// (BaudeInternal#695: html_links).
pub fn find_remote(text: &str, base: Option<&Path>) -> Vec<Found> {
    // (~ is that host's home, not this machine's; relative only with its folder known)
    let known = base.is_some();
    find_where(text, |raw| {
        let path = absolute(raw, base.unwrap_or(Path::new("/")));
        (!raw.starts_with('~') && (known || raw.starts_with('/')) && crate::html_links::is_html(&path)).then_some(path)
    })
}

/// The links in text: web addresses, and paths, each as at says (None: not one to link).
fn find_where(text: &str, at: impl Fn(&str) -> Option<PathBuf>) -> Vec<Found> {
    let mut found: Vec<Found> = URL
        .find_iter(text)
        .filter(|m| !text[..m.start()].ends_with(|c: char| c.is_alphanumeric() || c == '/'))
        .map(|m| Found { start: m.start(), end: m.end(), target: Target::Web(m.as_str().to_owned()) })
        .collect();
    // Regex matches are ordered and disjoint within each iterator. Only
    // URLs can overlap a path, so advance through those once.
    let urls = found.len();
    let mut url = 0;
    for caps in PATH.captures_iter(text) {
        let (Some(whole), Some(raw)) = (caps.get(0), caps.get(1)) else { continue };
        let before = text[..whole.start()].chars().next_back();
        let after = text[whole.end()..].chars().next();
        // (not inside a word, an address or another path; nor running on into one)
        let bounded = !before.is_some_and(|c| c.is_alphanumeric() || "_/.:~@-".contains(c))
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '/');
        while url < urls && found[url].end <= whole.start() {
            url += 1;
        }
        if !bounded || raw.as_str().len() < 3 || (url < urls && found[url].start < whole.end()) {
            continue;
        }
        if let Some(path) = at(raw.as_str()) {
            let line = caps.get(2).and_then(|l| l.as_str().parse().ok());
            found.push(Found { start: whole.start(), end: whole.end(), target: Target::File { path, line } });
        }
    }
    found.sort_by_key(|f| f.start);
    found
}

/// Where a [link](target) points, if at a file or folder that exists: relative to base,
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

/// Where a [link](target) in a chat on another host points, if at an HTML page there (absolute, or relative to
/// base, its folder there): its path (BaudeInternal#695).
pub fn resolve_remote_link(target: &str, base: Option<&Path>) -> Option<PathBuf> {
    if target.trim().is_empty() || target.starts_with('~') || (target.contains("://") && !target.starts_with("file://")) {
        return None;
    }
    let written = target.strip_prefix("file://").unwrap_or(target);
    let written = written.split(['#', '?']).next().unwrap_or_default();
    if !Path::new(written).is_absolute() && base.is_none() {
        return None;
    }
    let path = absolute(written, base.unwrap_or(Path::new("/")));
    crate::html_links::is_html(&path).then_some(path)
}

/// Where a [link](target) in a chat on another host points, if at a path there: not known to be there. An address, or a
/// path that needs a folder that isn't known: None.
pub fn resolve_on(target: &str, base: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let written = target.strip_prefix("file://").unwrap_or(target);
    if written.trim().is_empty() || written == "." || written.starts_with('#') || written.contains("://") || written.starts_with("mailto:") {
        return None;
    }
    let written = written.split('#').next().unwrap_or_default();
    let written = match written.rsplit_once(':') {
        Some((path, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => path,
        _ => written,
    };
    absolute_on(&percent_encoding::percent_decode_str(written).decode_utf8_lossy(), base, home)
}

/// A file link's href taken apart again: its path and line (the label's link handler's).
pub fn parse_href(href: &str) -> Option<(PathBuf, Option<u32>)> {
    let href = href.strip_prefix(FILE)?;
    match href.rsplit_once(':') {
        Some((path, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => Some((PathBuf::from(path), n.parse().ok())),
        _ => Some((PathBuf::from(href), None)),
    }
}

/// How to open path at line in the person's editor: template (settings.json's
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
    fn a_commits_message_keeps_its_angle_brackets() {
        let said = |a: &str, b: &str| assert_eq!(message_markdown(a), b);
        said("Return Vec<String>, not <T>", r"Return Vec\<String>, not \<T>");
        said("In `Vec<u8>` and ``a ` <b>``", "In `Vec<u8>` and ``a ` <b>``");
        said("One ` alone <b>", r"One ` alone \<b>");
        said("```rust\nlet a: Vec<u8>;\n```\n<b>", "```rust\nlet a: Vec<u8>;\n```\n\\<b>");
        said("Like so:\n\n    Vec<u8>\n\nand <b>", "Like so:\n\n    Vec<u8>\n\nand \\<b>");
        said("- a\n\n    b <c>", "- a\n\n    b \\<c>");
        said("See <https://example.com/a>, by <ada@example.com>", "See <https://example.com/a>, by <ada@example.com>");
        said(r"already \<b>", r"already \<b>");
    }

    #[test]
    fn a_pull_requests_pictures_are_githubs_own() {
        let said = |a: &str, b: &str| assert_eq!(githubs_pictures_only(a), b);
        let kept = "![a](https://github.com/user-attachments/assets/1) <img width=\"40\" src=\"https://raw.githubusercontent.com/o/r/a.png\">";
        said(kept, kept);
        said("![a](https://track.example/p.png \"t\")", "[a](https://track.example/p.png \"t\")");
        said("![](https://track.example/p.png)", "[https://track.example/p.png](https://track.example/p.png)");
        said("![a](/etc/p.png)", "[a](/etc/p.png)");
        said("![a][p] ![p]", "[a][p] [p]");
        said("<IMG alt='A b' src=https://track.example/p.png>", "<a href=\"https://track.example/p.png\">A b</a>");
        said("`![a](https://track.example/p.png)`", "`![a](https://track.example/p.png)`");
        assert!(!is_githubs_picture("https://github.com.example/a.png"));
        assert!(!is_githubs_picture("http://github.com/a.png"));
        assert!(!is_githubs_picture("https://github.com@track.example/a.png"));
    }

    #[test]
    fn copied_links_keep_the_editor_location_without_the_scheme() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("résumé notes.rs");
        std::fs::write(&file, "").unwrap();
        let (path, line) = resolve_link("résumé notes.rs#L42", dir.path()).unwrap();
        assert_eq!(path_at_line(&path, line), format!("{}:42", file.display()));
        assert_eq!(path_at_line(&path, None), file.display().to_string());
        assert_eq!(parse_href(&Target::File { path: path.clone(), line }.href()), Some((path, line)));
    }

    #[test]
    fn another_hosts_paths_against_its_folder_and_home() {
        let (base, home) = (Path::new("/srv/app"), Path::new("/home/dev"));
        let at = |target| resolve_on(target, Some(base), Some(home));
        assert_eq!(at("src/a%20b.rs#L7"), Some("/srv/app/src/a b.rs".into()));
        assert_eq!((at("~/x.pdf"), at("/etc/hosts:3")), (Some("/home/dev/x.pdf".into()), Some("/etc/hosts".into())));
        assert_eq!((at("https://x.y/a.png"), at("#top"), at("mailto:a@b.c")), (None, None, None));
        assert_eq!((resolve_on("a.png", None, None), resolve_on("~/a.png", None, None)), (None, None));
        let text = "~/x.pdf then src/a.rs:4 and https://x.y/z.rs";
        let found: Vec<Target> = candidates_on(text, Some(base), None).into_iter().map(|f| f.target).collect();
        assert_eq!(found, [Target::File { path: "/srv/app/src/a.rs".into(), line: Some(4) }, Target::Web("https://x.y/z.rs".into())]);
    }

    #[test]
    fn candidates_skip_paths_inside_multiple_web_addresses() {
        let text = "a.rs https://first.example/src/b.rs c.rs https://second.example/d.rs e.rs";
        let links = candidates(text, Path::new("/sample"));
        let files: Vec<_> = links.iter().filter(|l| matches!(l.target, Target::File { .. }))
            .map(|l| &text[l.start..l.end]).collect();
        assert_eq!(files, ["a.rs", "c.rs", "e.rs"]);
        assert_eq!(links.len(), 5);
    }

    #[test]
    fn paths_that_exist_and_addresses_are_links() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/app.rs"), "").unwrap();
        let text = "See src/app.rs:42 and src/nope.rs, and https://example.com/x. Not foo.bar/src/app.rs either.";
        let pending = candidates(text, dir.path());
        assert!(pending.iter().any(|link| &text[link.start..link.end] == "src/nope.rs"));
        let checked = std::thread::spawn(move || verified(pending)).join().unwrap();
        let found = find(text, dir.path());
        assert_eq!(found, checked);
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

/// Markdown's prose changed, its code (fenced, indented, `spans`) left as it is.
fn outside_code(text: &str, change: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prose = String::new();
    let mut fence: Option<(char, usize)> = None;
    // (indented code only starts after a blank line)
    let mut blank = true;
    // (what's indented under a list's item is its words)
    let mut list = false;
    let flush = |prose: &mut String, out: &mut String| out.push_str(&outside_spans(&std::mem::take(prose), &change));
    for line in text.split_inclusive('\n') {
        let bare = line.trim_start();
        let mark = bare.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| bare.chars().take_while(|c| *c == m).count());
        if let Some((of, n)) = fence {
            out.push_str(line);
            if mark == Some(of) && run >= n && bare.trim_end().chars().all(|c| c == of) {
                fence = None;
            }
            blank = false;
        } else if let Some(of) = mark.filter(|m| run >= 3 && (*m == '~' || !bare[run..].contains('`'))) {
            flush(&mut prose, &mut out);
            fence = Some((of, run));
            out.push_str(line);
        } else if bare.is_empty() || blank && !list && (line.starts_with("    ") || line.starts_with('\t')) {
            flush(&mut prose, &mut out);
            out.push_str(line);
            blank = true;
        } else {
            let digits = bare.bytes().take_while(u8::is_ascii_digit).count();
            let item = bare.starts_with(['-', '*', '+']) || digits > 0 && bare[digits..].starts_with(['.', ')']);
            list = item || list && (!blank || line.starts_with([' ', '\t']));
            prose.push_str(line);
            blank = false;
        }
    }
    flush(&mut prose, &mut out);
    out
}

/// A paragraph's words changed, its `code spans` left.
fn outside_spans(text: &str, change: impl Fn(&str) -> String) -> String {
    let (mut out, mut from, mut at) = (String::new(), 0, 0);
    let run = |at: usize| text[at..].bytes().take_while(|b| *b == b'`').count();
    while let Some(open) = text[at..].find('`').map(|n| at + n) {
        let n = run(open);
        let mut close = open + n;
        let end = loop {
            let Some(next) = text[close..].find('`').map(|n| close + n) else { break None };
            let m = run(next);
            close = next + m;
            if m == n {
                break Some(close);
            }
        };
        at = end.unwrap_or(open + n);
        if end.is_some() {
            out.push_str(&change(&text[from..open]));
            out.push_str(&text[open..at]);
            from = at;
        }
    }
    out + &change(&text[from..])
}

/// A commit's message as Markdown: what's between < and > in it is what someone typed (Vec<String>, <name>), not HTML
/// to be dropped. A link or an address in them (<https://…>, <ada@example.com>) stays one.
pub fn message_markdown(text: &str) -> String {
    outside_code(text, |prose| {
        let link = regex_lite::Regex::new(r"^<([A-Za-z][A-Za-z0-9+.-]{1,31}:[^\s<>]*|[^\s<>@:]+@[^\s<>@]+)>");
        let mut out = String::with_capacity(prose.len());
        let mut chars = prose.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            if c == '<' && !link.as_ref().is_ok_and(|re| re.is_match(&prose[at..])) {
                out.push('\\');
            }
            out.push(c);
            // (one that's escaped already)
            if c == '\\' && let Some((_, next)) = chars.next_if(|(_, n)| n.is_ascii_punctuation()) {
                out.push(next);
            }
        }
        out
    })
}

/// Whether a picture is one GitHub keeps itself: what's pasted into a pull request, or a file of a repository's.
pub fn is_githubs_picture(url: &str) -> bool {
    let host = url.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or("");
    host == "github.com" || host.ends_with(".githubusercontent.com") || host == "github.githubassets.com"
}

/// What someone wrote on GitHub, its pictures from anywhere else made links: opening a pull request doesn't tell a
/// stranger's server who's reading.
pub fn githubs_pictures_only(text: &str) -> String {
    let re = |s: &str| regex_lite::Regex::new(s).ok();
    let (Some(inline), Some(by_name), Some(tag), Some(attr)) = (
        re(r"!\[((?:[^\[\]\\]|\\.|\[[^\]]*\])*)\]\(\s*<?([^\s)>]*)"),
        re(r"!(\[[^\]]*\](?:\[|[^(]|$))"),
        re(r"(?is)<img\b[^>]*>"),
        re(r#"(?is)\b(src|alt)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#),
    ) else {
        return text.replace("![", "[").replace("<img", "&lt;img");
    };
    outside_code(text, |prose| {
        let said = inline.replace_all(prose, |c: &regex_lite::Captures| {
            let (alt, url) = (&c[1], &c[2]);
            match alt {
                _ if is_githubs_picture(url) => c[0].to_owned(),
                "" => c[0].replacen("![", &format!("[{url}"), 1),
                _ => c[0][1..].to_owned(),
            }
        });
        let said = by_name.replace_all(&said, "$1");
        tag.replace_all(&said, |c: &regex_lite::Captures| {
            let of = |name: &str| {
                let at = attr.captures_iter(&c[0]).find(|a| a[1].eq_ignore_ascii_case(name))?;
                (2..5).find_map(|n| at.get(n)).map(|m| m.as_str().to_owned())
            };
            let src = of("src").unwrap_or_default();
            if is_githubs_picture(&src) {
                return c[0].to_owned();
            }
            let alt = of("alt").filter(|a| !a.trim().is_empty()).unwrap_or_else(|| src.clone());
            format!("<a href=\"{src}\">{}</a>", alt.replace('<', "&lt;"))
        })
        .into_owned()
    })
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
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".lan")
        || host.ends_with(".internal") || host.ends_with(".home.arpa")
    {
        return false;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => on_the_web(ip),
        // (a name: one with a dot in it (a bare one, "router", is the local network's), and not an address written
        // another way (2130706433, 0x7f.1, 127.1), which the resolver takes as one)
        Err(_) => {
            host.contains('.')
                && !host.split('.').all(|label| label.is_empty() || label.chars().all(|c| c.is_ascii_hexdigit() || c == 'x'))
        }
    }
}

/// Whether an address is on the web: not this machine's, the local network's, link-local, carrier NAT's or unspecified
/// (an IPv4 one written as IPv6 judged as itself).
pub fn on_the_web(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast()
                || ip.octets()[0] == 0
                || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        }
        std::net::IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return on_the_web(v4.into());
            }
            let seg = ip.segments()[0];
            !(ip.is_loopback() || ip.is_unspecified() || (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80)
        }
    }
}

/// Whether every address a web address's host has is on the web (looked up now): a name that leads to this machine or
/// its network (127.0.0.1.nip.io) isn't fetched.
#[cfg(not(target_arch = "wasm32"))]
fn resolves_to_web(url: &str) -> bool {
    use std::net::ToSocketAddrs;
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let https = url.starts_with("https://");
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (h, after) = v6.split_once(']').unwrap_or((v6, ""));
            (h.to_owned(), after.strip_prefix(':').and_then(|p| p.parse().ok()))
        }
        None => match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_owned(), p.parse().ok()),
            None => (authority.to_owned(), None),
        },
    };
    let port = port.unwrap_or(if https { 443 } else { 80 });
    match (host.as_str(), port).to_socket_addrs() {
        Ok(addrs) => {
            let addrs: Vec<_> = addrs.collect();
            !addrs.is_empty() && addrs.iter().all(|a| on_the_web(a.ip()))
        }
        Err(_) => false,
    }
}

/// A file:// address's path (percent-decoded), if it's one: a Markdown picture of a file on this machine.
#[cfg(not(target_arch = "wasm32"))]
pub fn file_url_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // (file://host/path: only this machine's, an empty host or localhost)
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    path.starts_with('/').then(|| std::path::PathBuf::from(percent_encoding::percent_decode_str(path).decode_utf8_lossy().into_owned()))
}

/// The most a picture fetched from the web may be.
#[cfg(not(target_arch = "wasm32"))]
const WEB_IMAGE_MOST: u64 = 32 * 1024 * 1024;

/// A picture a reply names on the web fetched (blocking: off the main thread), its redirects followed while each stays
/// on the web (web_image_ok), a minute at most, WEB_IMAGE_MOST at most (both heads').
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_web_image(url: &str) -> Result<Vec<u8>, String> {
    // (a scene's: https://….invalid/NAME, a file of BAUDE_SCENE_WEB, a moment on its way: nothing fetched)
    #[cfg(feature = "meta-scenes")]
    if let Some((_, name)) = url.split_once(".invalid/").filter(|(_, name)| !name.contains(['/', '\\']))
        && let Some(folder) = std::env::var_os("BAUDE_SCENE_WEB")
    {
        std::thread::sleep(std::time::Duration::from_millis(400));
        return std::fs::read(std::path::Path::new(&folder).join(name)).map_err(|e| format!("{url}: {e}"));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .build()
        .into();
    let mut url = url.to_owned();
    for _ in 0..=5 {
        if !web_image_ok(&url) || !resolves_to_web(&url) {
            return Err(format!("not fetched: {url} isn't an address on the web"));
        }
        let mut got = agent.get(&url).call().map_err(|e| e.to_string())?;
        let status = got.status().as_u16();
        if (300..400).contains(&status) {
            let next = got.headers().get("location").and_then(|v| v.to_str().ok()).ok_or("a redirect to nowhere")?;
            url = joined(&url, next);
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("{url}: {status}"));
        }
        return got.body_mut().with_config().limit(WEB_IMAGE_MOST).read_to_vec().map_err(|e| e.to_string());
    }
    Err("too many redirects".into())
}

/// A redirect's address against the one it came from: whole, from the host's root, or beside it.
#[cfg(not(target_arch = "wasm32"))]
fn joined(base: &str, next: &str) -> String {
    if next.starts_with("http://") || next.starts_with("https://") {
        return next.to_owned();
    }
    let scheme_end = base.find("://").map_or(0, |i| i + 3);
    let root_end = base[scheme_end..].find('/').map_or(base.len(), |i| scheme_end + i);
    if let Some(rest) = next.strip_prefix("//") {
        return format!("{}{rest}", &base[..scheme_end]);
    }
    if next.starts_with('/') {
        return format!("{}{next}", &base[..root_end]);
    }
    let dir_end = base[..base.find(['?', '#']).unwrap_or(base.len())].rfind('/').filter(|&i| i >= root_end).map_or(base.len(), |i| i + 1);
    let dir = &base[..dir_end];
    if dir.ends_with('/') { format!("{dir}{next}") } else { format!("{dir}/{next}") }
}

#[cfg(test)]
mod web_fetch_tests {
    #[test]
    fn redirects_are_joined_to_where_they_came_from() {
        use super::joined;
        assert_eq!(joined("https://a.com/x/y.png", "https://b.com/z"), "https://b.com/z");
        assert_eq!(joined("https://a.com/x/y.png", "/z.png"), "https://a.com/z.png");
        assert_eq!(joined("https://a.com/x/y.png", "z.png"), "https://a.com/x/z.png");
        assert_eq!(joined("https://a.com", "z.png"), "https://a.com/z.png");
        assert_eq!(joined("https://a.com/x", "//c.com/q"), "https://c.com/q");
    }

    #[test]
    fn addresses_that_lead_home_are_refused() {
        use super::web_image_ok as ok;
        for bad in ["http://2130706433/", "http://0x7f.1/", "http://127.1/", "http://router/", "http://nas.lan/x.png",
                    "http://[::ffff:127.0.0.1]/", "http://[::ffff:10.0.0.1]/a.png", "http://0.0.0.0/"] {
            assert!(!ok(bad), "{bad}");
        }
        assert!(ok("https://example.com/a.png"));
        assert!(ok("https://[2606:4700::1111]/a.png"));
    }

    #[test]
    fn file_addresses_read_back_as_paths() {
        use super::file_url_path;
        assert_eq!(file_url_path("file:///tmp/a%20b.png").unwrap().to_str(), Some("/tmp/a b.png"));
        assert_eq!(file_url_path("file://localhost/tmp/a.png").unwrap().to_str(), Some("/tmp/a.png"));
        assert!(file_url_path("file://elsewhere/tmp/a.png").is_none());
        assert!(file_url_path("https://a.com/a.png").is_none());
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

    #[test]
    fn remote_chats_link_their_html_pages_only() {
        use super::{Target, find_remote, resolve_remote_link};
        use std::path::{Path, PathBuf};
        let found = find_remote("see /srv/site/index.html, ~/x.html, notes.md and https://a.b/c", None);
        let targets: Vec<_> = found.iter().map(|f| f.target.clone()).collect();
        assert_eq!(targets, vec![Target::File { path: PathBuf::from("/srv/site/index.html"), line: None }, Target::Web("https://a.b/c".into())]);
        let relative = find_remote("open out/report.htm", Some(Path::new("/srv/p")));
        assert_eq!(relative[0].target, Target::File { path: PathBuf::from("/srv/p/out/report.htm"), line: None });
        assert_eq!(resolve_remote_link("page.html#top", Some(Path::new("/srv/p"))), Some(PathBuf::from("/srv/p/page.html")));
        assert_eq!(resolve_remote_link("page.html", None), None);
        assert_eq!(resolve_remote_link("/srv/a.md", None), None);
    }
}
