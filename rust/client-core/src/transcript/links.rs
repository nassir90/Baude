//! What a link in a chat is and does (markdownview.resolve_path, link_markup, pr_pill, link_copied): a path that exists
//! (opened at its line), a web address, a pull request's pill (any repository's link; a bare #12 only for the chat's
//! own), a claude.ai artifact read as its title. Copying one gives its target whole.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use regex::Regex;

use crate::copy::say;

/// What a link goes to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Link {
    /// A web address (opened in the browser).
    Web(String),
    /// A file or folder that exists, at a line (opened in a code tab or the editor).
    File { path: String, line: Option<u32> },
    /// A pull request, drawn as its pill (its logo then its number). bare: written as a bare #12, copied as it reads.
    Pr {
        repo: String,
        number: u64,
        url: String,
        bare: bool,
    },
    /// An issue (opened on GitHub; the feedback repository's in the Feedback tab).
    Issue {
        repo: String,
        number: u64,
        url: String,
    },
    /// A claude.ai artifact, read as its title then ↗.
    Artifact(String),
    /// A Signal reference (baude-ref:…, side_panel::signal::links): its card opened by the side panel's Signal.
    Signal(String),
    /// The Git page on a branch, in a folder (a repository-changed note's Show in Git).
    Git {
        branch: Option<String>,
        folder: Option<String>,
    },
}

impl Link {
    /// What Copy Link gives (markdownview.link_copied): a file's path whole (:line), a pill's page, else the URL.
    pub fn copied(&self) -> String {
        match self {
            Link::Web(url) | Link::Artifact(url) | Link::Signal(url) => url.clone(),
            Link::File { path, line } => file_href(path, *line),
            Link::Pr {
                number, bare: true, ..
            } => number.to_string(),
            Link::Pr { url, .. } | Link::Issue { url, .. } => url.clone(),
            Link::Git { branch, .. } => branch.clone().unwrap_or_default(),
        }
    }

    /// Whether it's drawn shorter than where it goes (CONTRACTED: a pull request's pill as its number, an artifact as
    /// its title): copied with its text, it's copied as where it goes.
    pub fn contracted(&self) -> bool {
        matches!(self, Link::Pr { bare: false, .. } | Link::Artifact(_))
    }

    /// What its tooltip says: a file's full path, a URL.
    pub fn tooltip(&self) -> Option<String> {
        match self {
            Link::File { path, .. } => Some(path.clone()),
            Link::Web(url) | Link::Artifact(url) => Some(url.clone()),
            Link::Pr { url, .. } | Link::Issue { url, .. } => Some(url.clone()),
            Link::Git { .. } | Link::Signal(_) => None,
        }
    }

    /// The right-click menu's entries for it (P763): (copy key, what it copies).
    pub fn menu(&self) -> Vec<(String, String)> {
        match self {
            Link::File { path, line } => {
                vec![(say("code_view.copy_path", &[]), file_href(path, *line))]
            }
            Link::Git {
                branch: Some(branch),
                ..
            } => vec![(say("references.copy_name", &[]), branch.clone())],
            Link::Pr { url, .. } => vec![(say("tabs.copy_link", &[]), url.clone())],
            other => vec![(say("tabs.copy_link", &[]), other.copied())],
        }
    }
}

/// A file link's target: the path, :line after it (markdownview.file_href).
pub fn file_href(path: &str, line: Option<u32>) -> String {
    match line {
        Some(line) => format!("{path}:{line}"),
        None => path.to_owned(),
    }
}

fn path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"((?:~|\.{1,2})?/(?:[\w.@+-]+/)*[\w.@+-]*",
            r"|(?:[\w.@+-]+/)*[\w@+-][\w.@+-]*\.[A-Za-z0-9]{1,8}",
            r"|(?:[\w.@+-]+/)+(?:[\w@+-][\w.@+-]*)?",
            r")(?::(\d+)(?::\d+)?)?"
        ))
        .unwrap()
    })
}

/// Where a chat's paths are looked up: its folder, its home, and whether a path is there (a local stat, cached a couple
/// of seconds; another host's listing). None of these: no path is a link.
#[derive(Clone, Default)]
pub struct Paths {
    pub base: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// Another host's chat: whether a path exists there (its listings, as the host gives them); None: this machine's.
    pub remote: Option<std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>>,
}

impl std::fmt::Debug for Paths {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Paths")
            .field("base", &self.base)
            .field("home", &self.home)
            .finish()
    }
}

const EXISTS_FOR: Duration = Duration::from_secs(2);

fn exists_cached(path: &Path) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Instant, bool)>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    if let Some((when, ok)) = cache.get(path)
        && when.elapsed() < EXISTS_FOR
    {
        return *ok;
    }
    if cache.len() > 4096 {
        cache.clear();
    }
    let ok = path.exists();
    cache.insert(path.to_owned(), (Instant::now(), ok));
    ok
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

impl Paths {
    pub fn local(base: impl Into<PathBuf>) -> Self {
        Self {
            base: Some(base.into()),
            home: std::env::var_os("HOME").map(PathBuf::from),
            remote: None,
        }
    }

    fn absolute(&self, raw: &str) -> Option<PathBuf> {
        let raw = raw.strip_prefix("file://").unwrap_or(raw);
        let path = if let Some(rest) = raw.strip_prefix("~/") {
            self.home.as_ref()?.join(rest)
        } else if raw == "~" {
            self.home.clone()?
        } else {
            PathBuf::from(raw)
        };
        let path = if path.is_absolute() {
            path
        } else {
            self.base.as_ref()?.join(path)
        };
        Some(normalize(&path))
    }

    fn exists(&self, path: &Path) -> bool {
        match &self.remote {
            Some(there) => there(&path.to_string_lossy()),
            None => exists_cached(path),
        }
    }

    /// (absolute path, line) if text names a file or folder that exists (markdownview.resolve_path).
    pub fn resolve(&self, text: &str) -> Option<(String, Option<u32>)> {
        if self.base.is_none() && self.remote.is_none() {
            return None;
        }
        let text = text.strip_prefix("file://").unwrap_or(text);
        let (text, hash_line) = match text.rsplit_once("#L") {
            Some((path, line)) if line.chars().all(|c| c.is_ascii_digit()) && !line.is_empty() => {
                (path, line.parse().ok())
            }
            _ => (text, None),
        };
        let caps = path_re().captures(text)?;
        let whole = caps.get(0)?;
        if whole.start() != 0 || whole.end() != text.len() || caps[1].len() < 3 {
            return None;
        }
        let line = caps
            .get(2)
            .and_then(|l| l.as_str().parse().ok())
            .or(hash_line);
        let path = self.absolute(&caps[1])?;
        self.exists(&path)
            .then(|| (path.to_string_lossy().into_owned(), line))
    }

    /// A [text](target) link's file (markdownview.resolve_link): a link says it's a path, so no extension is needed.
    pub fn resolve_link(&self, url: &str) -> Option<(String, Option<u32>)> {
        if url.contains("://") && !url.starts_with("file://") {
            return None;
        }
        if let Some(hit) = self.resolve(url) {
            return Some(hit);
        }
        let url = url.strip_prefix("file://").unwrap_or(url);
        let (raw, line) = match url.rsplit_once("#L").or_else(|| url.rsplit_once(':')) {
            Some((path, line)) if !line.is_empty() && line.chars().all(|c| c.is_ascii_digit()) => {
                (path, line.parse().ok())
            }
            _ => (url, None),
        };
        let path = self.absolute(raw)?;
        self.exists(&path)
            .then(|| (path.to_string_lossy().into_owned(), line))
    }

    /// Plain text's paths that exist, as (byte range, link) (markdownview.link_paths).
    pub fn find(&self, text: &str) -> Vec<(std::ops::Range<usize>, Link)> {
        if self.base.is_none() && self.remote.is_none() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for caps in path_re().captures_iter(text) {
            let whole = caps.get(0).unwrap();
            let before = text[..whole.start()].chars().next_back();
            let after = text[whole.end()..].chars().next();
            if before.is_some_and(|c| c.is_alphanumeric() || "_/.:~@-".contains(c))
                || after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '/')
            {
                continue;
            }
            if let Some((path, line)) = self.resolve(whole.as_str()) {
                out.push((whole.range(), Link::File { path, line }));
            }
        }
        out
    }
}

/// A GitHub pull request link's (repo, number) (markdownview._PR_URL).
pub fn pr_of(url: &str) -> Option<(String, u64)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^https://github\.com/([\w.-]+/[\w.-]+)/pull/(\d+)(?:[/?#]\S*)?$").unwrap()
    });
    let caps = re.captures(url)?;
    Some((caps[1].to_owned(), caps[2].parse().ok()?))
}

/// A GitHub issue link's (repo, number).
pub fn issue_of(url: &str) -> Option<(String, u64)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^https://github\.com/([\w.-]+/[\w.-]+)/issues/(\d+)(?:[/?#]\S*)?$").unwrap()
    });
    let caps = re.captures(url)?;
    Some((caps[1].to_owned(), caps[2].parse().ok()?))
}

/// What a link with this target is: a pull request's pill, an artifact, a file that exists, else the web.
pub fn classify(url: &str, paths: &Paths) -> Option<Link> {
    if url.starts_with("baude-ref:") {  // (side_panel::signal::links::SCHEME)
        return Some(Link::Signal(url.to_owned()));
    }
    if let Some((repo, number)) = pr_of(url) {
        return Some(Link::Pr {
            repo,
            number,
            url: url.to_owned(),
            bare: false,
        });
    }
    if let Some((repo, number)) = issue_of(url) {
        return Some(Link::Issue {
            repo,
            number,
            url: url.to_owned(),
        });
    }
    if super::tool::artifact_url()
        .find(url)
        .is_some_and(|m| m.start() == 0 && m.end() == url.len())
    {
        return Some(Link::Artifact(url.to_owned()));
    }
    if !url.contains("://") || url.starts_with("file://") {
        return paths
            .resolve_link(url)
            .map(|(path, line)| Link::File { path, line });
    }
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
        return Some(Link::Web(url.to_owned()));
    }
    None
}

/// Where a pull request stands, as its pill is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl PrState {
    /// Its words, for a pill's tooltip (references.pr_*); None: open.
    pub fn said(self) -> Option<String> {
        match self {
            PrState::Open => None,
            PrState::Draft => Some(say("references.pr_draft", &[])),
            PrState::Merged => Some(say("references.pr_merged", &[])),
            PrState::Closed => Some(say("references.pr_closed_unmerged", &[])),
        }
    }
}

/// What's known of repositories' pull requests (lookupgit.PULLS): their states, read with gh in the background, and
/// the chat's own repository (its folder's origin), what a bare #12 means.
#[derive(Default)]
pub struct Pulls {
    states: HashMap<String, HashMap<u64, PrState>>,
    asked: std::collections::HashSet<String>,
    /// gh said it's signed out (a read of any repository's).
    signed_out: bool,
}

/// The gh CLI, or None (fixes.gh_path): BAUDE_GH another (a stand-in, for tests), or empty for none.
pub fn gh_path() -> Option<PathBuf> {
    if let Some(gh) = std::env::var_os("BAUDE_GH") {
        return (!gh.is_empty()).then(|| PathBuf::from(gh));
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("gh"))
        .chain(["/opt/homebrew/bin/gh", "/usr/local/bin/gh"].map(PathBuf::from))
        .find(|p| p.is_file())
}

/// Whether a pull request of repo's is drawn as a pill (markdownview.pr_pill): its pull requests have been read, or
/// it's a link whose shape says it's one (any_repo) and gh can read them (there, not signed out). Else it stays the
/// link it was, as written.
pub fn pillable(repo: &str, any_repo: bool) -> bool {
    let key = repo.to_lowercase();
    let _ = pr_state(&key, 0);
    let known = pulls().lock().unwrap();
    known.states.contains_key(&key) || (any_repo && gh_path().is_some() && !known.signed_out)
}

fn pulls() -> &'static Mutex<Pulls> {
    static PULLS: OnceLock<Mutex<Pulls>> = OnceLock::new();
    PULLS.get_or_init(Default::default)
}

/// Where a repository's pull request stands, if it's been read; asks gh for its pull requests once, in the background
/// (the next drawing has them).
pub fn pr_state(repo: &str, number: u64) -> Option<PrState> {
    let key = repo.to_lowercase();
    let mut known = pulls().lock().unwrap();
    if let Some(found) = known.states.get(&key) {
        return found.get(&number).copied();
    }
    if known.asked.insert(key.clone()) {
        let Some(gh) = gh_path() else { return None };
        std::thread::spawn(move || {
            let out = std::process::Command::new(gh)
                .args([
                    "pr",
                    "list",
                    "--repo",
                    &key,
                    "--state",
                    "all",
                    "--limit",
                    "300",
                    "--json",
                    "number,state,isDraft",
                ])
                .output()
                .ok();
            if out
                .as_ref()
                .is_some_and(|o| String::from_utf8_lossy(&o.stderr).contains("gh auth login"))
            {
                pulls().lock().unwrap().signed_out = true;
                return;
            }
            let Some(read) = out
                .filter(|out| out.status.success())
                .and_then(|out| serde_json::from_slice::<serde_json::Value>(&out.stdout).ok())
            else {
                return;
            };
            let read = Some(read);
            let mut found = HashMap::new();
            for pr in read
                .as_ref()
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let Some(number) = pr["number"].as_u64() else {
                    continue;
                };
                let state = match (pr["state"].as_str(), pr["isDraft"] == true) {
                    (Some("MERGED"), _) => PrState::Merged,
                    (Some("CLOSED"), _) => PrState::Closed,
                    (_, true) => PrState::Draft,
                    _ => PrState::Open,
                };
                found.insert(number, state);
            }
            pulls().lock().unwrap().states.insert(key, found);
        });
    }
    None
}

/// Whether a repository's pull requests have been read and number is one of them (a bare #12 is a pill only then).
pub fn known_pr(repo: &str, number: u64) -> bool {
    let _ = pr_state(repo, number);
    pulls()
        .lock()
        .unwrap()
        .states
        .get(&repo.to_lowercase())
        .is_some_and(|found| found.contains_key(&number))
}

/// The GitHub repository (owner/name) a folder's checkout is, from its origin (lookupgit.GITHUB.own_repository).
pub fn repo_of(folder: &Path) -> Option<String> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<String>>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    if let Some(found) = cache.get(folder) {
        return found.clone();
    }
    let mut dir = Some(folder);
    let mut found = None;
    while let Some(here) = dir {
        let git = here.join(".git");
        let config = if git.is_file() {
            std::fs::read_to_string(&git).ok().and_then(|text| {
                let gitdir = text.trim().strip_prefix("gitdir:")?.trim().to_owned();
                let common = Path::new(&gitdir).join("commondir");
                let base = std::fs::read_to_string(&common)
                    .map(|c| Path::new(&gitdir).join(c.trim()))
                    .unwrap_or_else(|_| PathBuf::from(&gitdir));
                std::fs::read_to_string(base.join("config")).ok()
            })
        } else {
            std::fs::read_to_string(git.join("config")).ok()
        };
        if let Some(config) = config {
            let mut in_origin = false;
            for line in config.lines() {
                let line = line.trim();
                if line.starts_with('[') {
                    in_origin = line == "[remote \"origin\"]";
                } else if in_origin
                    && let Some(url) = line.strip_prefix("url =").or(line.strip_prefix("url="))
                {
                    let url = url.trim().trim_end_matches(".git");
                    found = url
                        .split_once("github.com")
                        .map(|(_, rest)| rest.trim_start_matches([':', '/']).to_owned())
                        .filter(|repo| repo.split('/').count() == 2);
                }
            }
            break;
        }
        dir = here.parent();
    }
    cache.insert(folder.to_owned(), found.clone());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_that_exist_are_links_and_others_stay_text() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/app.py"), "x").unwrap();
        let paths = Paths::local(dir.path());
        let found = paths.find("see src/app.py:42 and src/gone.py, not xsrc/app.py");
        assert_eq!(found.len(), 1);
        let (range, link) = &found[0];
        assert_eq!(range.start, 4);
        assert!(matches!(link, Link::File { line: Some(42), .. }));
        assert_eq!(
            link.copied(),
            format!("{}/src/app.py:42", dir.path().display())
        );
        assert!(
            paths
                .resolve_link("src/app.py#L3")
                .is_some_and(|(_, l)| l == Some(3))
        );
    }

    #[test]
    fn pull_request_links_are_pills_of_any_repository() {
        let paths = Paths::default();
        assert!(matches!(
            classify("https://github.com/a/b/pull/12", &paths),
            Some(Link::Pr { number: 12, .. })
        ));
        assert!(matches!(
            classify("https://claude.ai/artifact/x1", &paths),
            Some(Link::Artifact(_))
        ));
        assert!(matches!(
            classify("https://example.com", &paths),
            Some(Link::Web(_))
        ));
    }
}
