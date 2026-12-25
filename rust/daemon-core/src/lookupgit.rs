//! Git and GitHub for the catalogue: running git (`git`), and the pull requests and issues
//! of the GitHub repositories a folder's checkout came from (`GITHUB`), read with the gh CLI, only ever with GET, kept
//! on disk for the next start and asked again with the ETag of the last answer.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::Duration,
};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::wording::say;

const GITHUB_LOOK_S: f64 = 60.0;
const GITHUB_PLAIN_S: f64 = 300.0;
const GITHUB_LOOKS_A_MINUTE: f64 = 6.0;
const GITHUB_REPOS: usize = 24;
const GITHUB_RECENT: usize = 50;
const GITHUB_OPEN: usize = 100;
const GITHUB_KEEP: i64 = 100;
const GITHUB_OUT_S: f64 = 600.0;
const GITHUB_GONE_S: f64 = 3600.0;
const GITHUB_TIMEOUT_S: u64 = 30;
const GITHUB_BACKOFF_S: f64 = 1800.0;
const GITHUB_SCAN_S: f64 = 300.0;

/// The git to run (macOS's /usr/bin/git stand-in asked once for the developer tools' own).
pub(crate) fn git_exe() -> &'static str {
    static GIT: OnceLock<String> = OnceLock::new();
    GIT.get_or_init(|| {
        let mut path =
            crate::deps::which("git").map_or_else(|| "git".to_owned(), |p| p.display().to_string());
        if cfg!(target_os = "macos") && path == "/usr/bin/git" {
            let found = output(Command::new("xcrun").args(["--find", "git"]), 10)
                .map(|(_, out, _)| String::from_utf8_lossy(&out).trim().to_owned())
                .unwrap_or_default();
            if !found.is_empty() && is_executable(Path::new(&found)) {
                path = found;
            }
        }
        path
    })
}

fn is_executable(path: &Path) -> bool {
    crate::platform::is_executable(path)
}

/// A program's (exit code, stdout, stderr), killed after timeout seconds (None then, or if it couldn't start).
pub(crate) fn output(cmd: &mut Command, timeout: u64) -> Option<(i32, Vec<u8>, Vec<u8>)> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let mut err = child.stderr.take()?;
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut b);
        b
    });
    let err_reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut err, &mut b);
        b
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout);
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    Some((
        code,
        reader.join().unwrap_or_default(),
        err_reader.join().unwrap_or_default(),
    ))
}

/// git's output in cwd (by -C), or None if it failed or git isn't there.
pub(crate) fn git(cwd: Option<&Path>, args: &[&str], timeout: u64) -> Option<String> {
    git_raw(cwd, args, timeout).map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub(crate) fn git_raw(cwd: Option<&Path>, args: &[&str], timeout: u64) -> Option<Vec<u8>> {
    if let Some(cwd) = cwd
        && !cwd.is_dir()
    {
        return None;
    }
    let mut cmd = crate::gitread::git_reader();
    if let Some(cwd) = cwd {
        cmd.arg("-C").arg(cwd);
    }
    cmd.args(args);
    let (code, out, _) = output(&mut cmd, timeout)?;
    (code == 0).then_some(out)
}

/// A pull request's logo, or an issue's.
pub(crate) fn github_icon(issue: bool, state: &str) -> &'static str {
    if issue {
        return if state == "closed" {
            "issue_closed"
        } else {
            "issue"
        };
    }
    match state {
        "merged" => "pr_merged",
        "closed" => "pr_closed",
        _ => "pr_open",
    }
}

/// The gh CLI, or None (BAUDE_GH: another, or empty for none).
pub(crate) fn gh_path() -> Option<PathBuf> {
    if let Ok(gh) = std::env::var("BAUDE_GH") {
        return (!gh.is_empty()).then(|| PathBuf::from(gh));
    }
    crate::deps::which("gh").or_else(|| {
        ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"]
            .iter()
            .map(PathBuf::from)
            .find(|p| is_executable(p))
    })
}

fn github_remote() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|[/@])(?:www\.)?github\.com[:/]([\w-][\w.-]*/[\w-][\w.-]*?)(?:\.git)?/?$")
            .unwrap()
    })
}

/// The GitHub repositories a checkout came from: its origin's and its upstream's, else the first it has.
fn github_remotes(checkout: &Path) -> Vec<String> {
    let mut named: Vec<(String, String)> = Vec::new();
    for line in git(
        Some(checkout),
        &["config", "--get-regexp", r"^remote\..*\.url$"],
        5,
    )
    .unwrap_or_default()
    .lines()
    {
        let (key, url) = line.split_once(' ').unwrap_or((line, ""));
        if let Some(m) = github_remote().captures(url.trim())
            && !m[1].contains("..")
            && key.len() > "remote.".len() + ".url".len()
        {
            let name = key["remote.".len()..key.len() - ".url".len()].to_owned();
            if !named.iter().any(|(n, _)| *n == name) {
                named.push((name, m[1].to_owned()));
            }
        }
    }
    let mut wanted: Vec<String> = ["origin", "upstream"]
        .iter()
        .filter_map(|n| named.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()))
        .collect();
    if wanted.is_empty() {
        wanted = named.into_iter().take(1).map(|(_, v)| v).collect();
    }
    let mut out = Vec::new();
    for w in wanted {
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// The git checkout a folder's in (its top), or None.
fn github_checkout(folder: &Path) -> Option<String> {
    let top = git(Some(folder), &["rev-parse", "--show-toplevel"], 5)?;
    let top = top.trim();
    (!top.is_empty()).then(|| top.to_owned())
}

/// GitHub's answer to a GET of path: (status, headers lower case, body, gh's exit code).
fn gh_get(
    path: &str,
    etag: Option<&str>,
) -> (Option<u16>, HashMap<String, String>, Vec<u8>, Option<i32>) {
    let Some(exe) = gh_path() else {
        return (None, HashMap::new(), Vec::new(), None);
    };
    let mut cmd = Command::new(exe);
    cmd.args([
        "api",
        "--hostname",
        "github.com",
        "--method",
        "GET",
        "-i",
        "-H",
        "Accept: application/vnd.github+json",
    ]);
    if let Some(etag) = etag.filter(|e| !e.is_empty()) {
        cmd.args(["-H", &format!("If-None-Match: {etag}")]);
    }
    cmd.arg(path)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1");
    let Some((code, out, _)) = output(&mut cmd, GITHUB_TIMEOUT_S) else {
        return (None, HashMap::new(), Vec::new(), None);
    };
    static STATUS: OnceLock<regex::bytes::Regex> = OnceLock::new();
    static SPLIT: OnceLock<regex::bytes::Regex> = OnceLock::new();
    let status = STATUS.get_or_init(|| regex::bytes::Regex::new(r"^HTTP/[\d.]+ (\d+)").unwrap());
    let Some(m) = status.captures(&out) else {
        return (None, HashMap::new(), Vec::new(), Some(code));
    };
    let status: u16 = String::from_utf8_lossy(&m[1]).parse().unwrap_or(0);
    let split = SPLIT.get_or_init(|| regex::bytes::Regex::new(r"\r?\n\r?\n").unwrap());
    let (head, body) = match split.find(&out) {
        Some(at) => (&out[..at.start()], out[at.end()..].to_vec()),
        None => (&out[..], Vec::new()),
    };
    let mut headers = HashMap::new();
    for line in String::from_utf8_lossy(head).lines().skip(1) {
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        headers.insert(name.trim().to_lowercase(), value.trim().to_owned());
    }
    (Some(status), headers, body, Some(code))
}

/// An issue or a pull request as GitHub's REST API says it, as far as it's read here.
#[derive(Deserialize)]
struct GhItem {
    number: i64,
    #[serde(default, deserialize_with = "crate::given::string")]
    title: Option<String>,
    /// (a pull request's, in the issues list: present, null or not, on a pull request)
    #[serde(default, deserialize_with = "crate::given::present")]
    pull_request: Option<Option<GhPull>>,
    #[serde(default, deserialize_with = "crate::given::present")]
    merged_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::given::string")]
    state: Option<String>,
    #[serde(default, deserialize_with = "crate::given::truthy")]
    draft: bool,
    #[serde(default, deserialize_with = "crate::given::string")]
    updated_at: Option<String>,
}

#[derive(Deserialize)]
struct GhPull {
    #[serde(default, deserialize_with = "crate::given::string")]
    merged_at: Option<String>,
}

/// What's kept of an issue or a pull request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Kept {
    number: i64,
    title: String,
    pr: bool,
    state: String,
    draft: bool,
    updated: String,
}

impl GhItem {
    /// What's kept of it.
    fn kept(self) -> Kept {
        static SPACE: OnceLock<Regex> = OnceLock::new();
        let space = SPACE.get_or_init(|| Regex::new(r"\s+").unwrap());
        let title: String =
            space.replace_all(self.title.as_deref().unwrap_or(""), " ").trim().chars().take(300).collect();
        let pr = self.pull_request.is_some() || self.merged_at.is_some();
        let merged = match &self.pull_request {
            Some(Some(pull)) => pull.merged_at.as_deref(),
            _ => self.merged_at.as_ref().and_then(|m| m.as_deref()),
        };
        let state = if merged.is_some_and(|m| !m.is_empty()) {
            "merged"
        } else if self.state.as_deref() == Some("closed") {
            "closed"
        } else {
            "open"
        };
        Kept {
            number: self.number,
            title,
            pr,
            state: state.to_owned(),
            draft: self.draft,
            updated: self.updated_at.unwrap_or_default(),
        }
    }
}

/// An item of a folder's catalogue (what ⌘K and @ list): a name, what it is, and where.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Item {
    pub surface: String,
    pub canonical: String,
    pub faint: bool,
    pub icon: Option<String>,
    pub what: String,
    pub summary: String,
    pub kind: String,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub entry: Option<ItemEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A catalogue's entry of an item: its kind, a hint, where it was found ((what, where) each), a running database's
/// places, when it last changed, a pull request's or an issue's own.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ItemEntry {
    pub kind: String,
    pub hint: Option<String>,
    pub sources: Vec<(String, String)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub db: Vec<DbPlace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<Listed>,
}

/// A running database a name's in: its table (if it's one), the database, its container, its engine.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct DbPlace {
    pub table: Option<String>,
    pub database: String,
    pub container: String,
    pub engine: String,
}

/// A pull request or an issue as an item has it: what's kept, its repository and its address.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Listed {
    #[serde(flatten)]
    kept: Kept,
    repo: String,
    url: String,
}

/// An item of the catalogue's for a pull request or an issue kept.
fn github_listing(repo: &str, kept: &Kept) -> Item {
    let (number, pr, state) = (kept.number, kept.pr, kept.state.as_str());
    let what = if pr {
        match state {
            "merged" => say("lookup.merged_pull_request", &[]),
            "closed" => say("lookup.closed_pull_request", &[]),
            _ if kept.draft => say("lookup.draft_pull_request", &[]),
            _ => say("lookup.pull_request", &[]),
        }
    } else if state == "closed" {
        say("lookup.closed_issue", &[])
    } else {
        say("lookup.issue", &[])
    };
    let url = format!(
        "https://github.com/{repo}/{}/{number}",
        if pr { "pull" } else { "issues" }
    );
    let surface = format!("{repo}#{number}");
    let kind = if pr { "pr" } else { "issue" };
    Item {
        canonical: surface.clone(),
        surface,
        faint: false,
        icon: Some(github_icon(!pr, state).to_owned()),
        summary: format!("{} · {repo}", kept.title),
        kind: kind.to_owned(),
        path: None,
        line: None,
        entry: Some(ItemEntry {
            kind: kind.to_owned(),
            hint: None,
            sources: vec![(what.clone(), repo.to_owned())],
            db: Vec::new(),
            at: None,
            github: Some(Listed { kept: kept.clone(), repo: repo.to_owned(), url }),
        }),
        what,
        label: Some(number.to_string()),
    }
}

struct Repo {
    listing: Vec<Item>,
    recent: Vec<Kept>,
    open: Vec<Kept>,
    /// Each list's ETag (recent, open), as GitHub last said it.
    etags: BTreeMap<String, String>,
    looked: f64,
    paused: f64,
    open_due: bool,
    pulls: bool,
    /// GitHub's been asked for it since the host started, whatever it said.
    asked: bool,
}

struct InFolder {
    repos: Vec<String>,
    at: f64,
    keys: Vec<String>,
    parts: Option<Vec<usize>>,
}

#[derive(Default)]
struct State {
    lists: HashMap<String, Vec<Item>>,
    repos: HashMap<String, Repo>,
    folders: Vec<(String, InFolder)>,
    paused: f64,
    fails: u32,
    out: bool,
    publishes: usize,
}

impl State {
    fn coming(&self, folder: &str, now: f64) -> bool {
        if self.lists.contains_key(folder) || self.out || now < self.paused {
            return false;
        }
        let known = self.folders.iter().find(|(f, k)| f == folder || k.keys.iter().any(|k| k == folder));
        known.is_none_or(|(_, k)| k.repos.iter().any(|r| self.repos.get(r).is_none_or(|r| !r.asked && now >= r.paused)))
    }
}

/// The pull requests and issues of the GitHub repositories in the folders in use.
pub(crate) struct GitHub {
    state: Mutex<State>,
    /// (one round at a time)
    one: Mutex<()>,
    todo: Mutex<Vec<String>>,
    running: Mutex<bool>,
}

pub(crate) static GITHUB: OnceLock<GitHub> = OnceLock::new();

pub(crate) fn github() -> &'static GitHub {
    GITHUB.get_or_init(|| GitHub {
        state: Mutex::new(State::default()),
        one: Mutex::new(()),
        todo: Mutex::new(Vec::new()),
        running: Mutex::new(false),
    })
}

impl GitHub {
    /// The items of the repositories in a folder, as they were last read, or None (NOTHING) if none were.
    pub(crate) fn listed(&self, folder: &str) -> Option<Vec<Item>> {
        self.state.lock().unwrap().lists.get(folder).cloned()
    }

    /// Whether a folder's first items may still come: its repositories not found yet, or one GitHub hasn't been asked
    /// for and can be.
    pub(crate) fn coming(&self, folder: &str) -> bool {
        self.state.lock().unwrap().coming(folder, crate::state::now())
    }

    /// Look at the repositories in use, if it's time to: at once, not waiting for it.
    pub(crate) fn look(&'static self, folders: &[String]) {
        let folders: Vec<String> = folders.iter().filter(|f| !f.is_empty()).cloned().collect();
        if folders.is_empty() || gh_path().is_none() {
            return;
        }
        self.todo.lock().unwrap().extend(folders);
        let mut running = self.running.lock().unwrap();
        if !*running {
            *running = true;
            let _ = std::thread::Builder::new()
                .name("lookup-github".into())
                .spawn(move || {
                    loop {
                        let folders = std::mem::take(&mut *self.todo.lock().unwrap());
                        if folders.is_empty() {
                            let mut running = self.running.lock().unwrap();
                            if self.todo.lock().unwrap().is_empty() {
                                *running = false;
                                return;
                            }
                            continue;
                        }
                        self.round(&folders);
                    }
                });
        }
    }

    fn round(&self, folders: &[String]) {
        if gh_path().is_none() {
            return;
        }
        let _one = self.one.lock().unwrap();
        let repos = self.in_use(folders);
        {
            let mut st = self.state.lock().unwrap();
            for repo in &repos {
                if !st.repos.contains_key(repo) {
                    let r = load(repo);
                    st.repos.insert(repo.clone(), r);
                }
            }
            publish(&mut st);
        }
        let every = GITHUB_LOOK_S.max(60.0 * repos.len() as f64 / GITHUB_LOOKS_A_MINUTE);
        for repo in &repos {
            let now = crate::state::now();
            let due = {
                let st = self.state.lock().unwrap();
                if now < st.paused {
                    break;
                }
                let r = &st.repos[repo];
                let wait = if r.etags.get("recent").is_some_and(|e| !e.is_empty()) {
                    every
                } else {
                    GITHUB_PLAIN_S
                };
                now >= r.paused && now - r.looked >= wait
            };
            if due {
                self.read(repo);
                let mut st = self.state.lock().unwrap();
                if let Some(r) = st.repos.get_mut(repo) {
                    r.asked = true;
                }
                publish(&mut st);
            }
        }
    }

    fn in_use(&self, folders: &[String]) -> Vec<String> {
        let mut seen_folders: Vec<&String> = Vec::new();
        for f in folders {
            if !seen_folders.contains(&f) {
                seen_folders.push(f);
            }
        }
        let each: Vec<Vec<String>> = seen_folders.iter().map(|f| self.in_folder(f)).collect();
        let mut order: Vec<String> = each.iter().filter_map(|r| r.first().cloned()).collect();
        let longest = each.iter().map(Vec::len).max().unwrap_or(0);
        for i in 1..longest {
            order.extend(each.iter().filter_map(|r| r.get(i).cloned()));
        }
        let mut out = Vec::new();
        for r in order {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out.truncate(GITHUB_REPOS);
        out
    }

    fn in_folder(&self, folder: &str) -> Vec<String> {
        {
            let st = self.state.lock().unwrap();
            if let Some((_, k)) = st.folders.iter().find(|(f, _)| f == folder)
                && crate::state::now() - k.at <= GITHUB_SCAN_S
            {
                return k.repos.clone();
            }
        }
        let top = github_checkout(Path::new(folder));
        let mut repos = top
            .as_deref()
            .map(|t| github_remotes(Path::new(t)))
            .unwrap_or_default();
        repos.truncate(GITHUB_REPOS);
        let mut keys = vec![folder.to_owned()];
        if let Some(t) = top
            && t != folder
        {
            keys.push(t);
        }
        let mut st = self.state.lock().unwrap();
        let known = InFolder {
            repos: repos.clone(),
            at: crate::state::now(),
            keys,
            parts: None,
        };
        match st.folders.iter_mut().find(|(f, _)| f == folder) {
            Some((_, k)) => {
                let parts = k.parts.take();
                *k = known;
                k.parts = parts;
            }
            None => st.folders.push((folder.to_owned(), known)),
        }
        repos
    }

    fn read(&self, repo: &str) {
        self.state
            .lock()
            .unwrap()
            .repos
            .get_mut(repo)
            .unwrap()
            .looked = crate::state::now();
        let query_recent =
            format!("state=all&sort=updated&direction=desc&per_page={GITHUB_RECENT}");
        let mut recent = self.get(repo, "recent", &query_recent);
        if recent == "no issues" {
            {
                let mut st = self.state.lock().unwrap();
                let r = st.repos.get_mut(repo).unwrap();
                r.pulls = true;
                r.etags.clear();
            }
            recent = self.get(repo, "recent", &query_recent);
        }
        if recent == "changed" {
            self.state
                .lock()
                .unwrap()
                .repos
                .get_mut(repo)
                .unwrap()
                .open_due = true;
        }
        let open_due = self.state.lock().unwrap().repos[repo].open_due;
        if matches!(recent, "changed" | "same")
            && open_due
            && matches!(
                self.get(
                    repo,
                    "open",
                    &format!("state=open&sort=updated&direction=desc&per_page={GITHUB_OPEN}")
                ),
                "changed" | "same"
            )
        {
            self.state
                .lock()
                .unwrap()
                .repos
                .get_mut(repo)
                .unwrap()
                .open_due = false;
        }
    }

    fn get(&self, repo: &str, which: &str, query: &str) -> &'static str {
        let (pulls, etag) = {
            let st = self.state.lock().unwrap();
            let r = &st.repos[repo];
            (
                r.pulls,
                r.etags.get(which).cloned(),
            )
        };
        let path = format!(
            "repos/{repo}/{}?{query}",
            if pulls { "pulls" } else { "issues" }
        );
        let (status, head, body, code) = gh_get(&path, etag.as_deref());
        let now = crate::state::now();
        let mut st = self.state.lock().unwrap();
        if code == Some(4) || status == Some(401) {
            st.out = true;
            st.paused = now + GITHUB_OUT_S;
            return "failed";
        }
        let Some(status) = status.filter(|s| *s < 500) else {
            st.fails += 1;
            st.paused = now + GITHUB_BACKOFF_S.min(GITHUB_LOOK_S * 2f64.powi(st.fails as i32));
            return "failed";
        };
        st.fails = 0;
        st.out = false;
        let left = head
            .get("x-ratelimit-remaining")
            .cloned()
            .unwrap_or_default();
        let reset: f64 = head
            .get("x-ratelimit-reset")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let wait: f64 = head
            .get("retry-after")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        if (status == 403 || status == 429) && (wait != 0.0 || left == "0") {
            st.paused = (now + wait).max(reset).max(now + GITHUB_LOOK_S);
            return "failed";
        }
        if !left.is_empty()
            && left.bytes().all(|b| b.is_ascii_digit())
            && left.parse::<i64>().unwrap_or(0) < GITHUB_KEEP
        {
            st.paused = st.paused.max(reset);
        }
        if status == 304 {
            return "same";
        }
        let r = st.repos.get_mut(repo).unwrap();
        if status == 410 && !r.pulls {
            return "no issues";
        }
        if status != 200 {
            r.paused = now + GITHUB_GONE_S;
            if status == 404 {
                r.listing.clear();
                r.recent.clear();
                r.open.clear();
                r.etags.clear();
                let _ = std::fs::remove_file(path_of(repo));
            }
            return "gone";
        }
        let Some(items) = crate::given::parse::<Vec<GhItem>>(&body) else {
            return "failed";
        };
        let kept: Vec<Kept> = items.into_iter().map(GhItem::kept).collect();
        let same = if which == "recent" {
            kept == r.recent
        } else {
            kept == r.open
        };
        if which == "recent" {
            r.recent = kept;
        } else {
            r.open = kept;
        }
        r.etags.insert(which.into(), head.get("etag").cloned().unwrap_or_default());
        if !same {
            r.listing = listing(repo, &r.recent, &r.open);
        }
        save(repo, r);
        if same { "same" } else { "changed" }
    }
}

/// A repository's two lists as one, the latest first.
fn listing(repo: &str, recent: &[Kept], open: &[Kept]) -> Vec<Item> {
    let mut all: Vec<&Kept> = recent.iter().chain(open).collect();
    all.sort_by(|a, b| a.updated.cmp(&b.updated));
    let mut latest: Vec<(i64, &Kept)> = Vec::new();
    for it in all {
        match latest.iter_mut().find(|(k, _)| *k == it.number) {
            Some((_, v)) => *v = it,
            None => latest.push((it.number, it)),
        }
    }
    let mut items: Vec<&Kept> = latest.into_iter().map(|(_, v)| v).collect();
    items.sort_by(|a, b| b.updated.cmp(&a.updated));
    items
        .into_iter()
        .map(|it| github_listing(repo, it))
        .collect()
}

/// What's listed for each folder as things are: nothing while signed out.
fn publish(st: &mut State) {
    let out = st.out;
    let mut updates: Vec<(Vec<String>, Vec<Item>)> = Vec::new();
    let State { folders, repos, .. } = st;
    for (_, folder) in folders.iter_mut() {
        let parts: Vec<&Repo> = if out {
            vec![]
        } else {
            folder.repos.iter().filter_map(|r| repos.get(r)).collect()
        };
        // (a list is a new one only if one of its parts changed: their ids are their listings' addresses)
        let ids: Vec<usize> = parts
            .iter()
            .map(|r| r.listing.as_ptr() as usize ^ r.listing.len())
            .collect();
        if folder.parts.as_ref() != Some(&ids) {
            folder.parts = Some(ids);
            let made: Vec<Item> = parts
                .iter()
                .flat_map(|r| r.listing.iter().cloned())
                .collect();
            updates.push((folder.keys.clone(), made));
        }
    }
    for (keys, made) in updates {
        for key in keys {
            if !made.is_empty() || st.lists.contains_key(&key) {
                st.lists.insert(key, made.clone());
                st.publishes += 1;
            }
        }
    }
}

fn path_of(repo: &str) -> PathBuf {
    let cache = crate::state::xdg("XDG_CACHE_HOME", ".cache");
    let quoted: String = url::form_urlencoded::byte_serialize(repo.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    cache
        .join("baude")
        .join("github")
        .join(format!("{quoted}.json"))
}

fn load(repo: &str) -> Repo {
    let mut r = Repo {
        listing: vec![],
        recent: vec![],
        open: vec![],
        etags: BTreeMap::new(),
        looked: 0.0,
        paused: 0.0,
        open_due: false,
        pulls: false,
        asked: false,
    };
    if let Some(kept) = std::fs::read(path_of(repo)).ok().and_then(|b| crate::given::parse::<Saved>(&b)) {
        r.listing = listing(repo, &kept.recent, &kept.open);
        r.recent = kept.recent;
        r.open = kept.open;
        r.etags = kept.etags;
        r.pulls = kept.pulls;
    }
    r
}

/// A repository's lists as they're kept between runs.
#[derive(Serialize, Deserialize)]
struct Saved {
    recent: Vec<Kept>,
    open: Vec<Kept>,
    etags: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "crate::given::truthy")]
    pulls: bool,
}

fn save(repo: &str, r: &Repo) {
    let body = Saved { recent: r.recent.clone(), open: r.open.clone(), etags: r.etags.clone(), pulls: r.pulls };
    let _ = crate::state::write_json(&path_of(repo), &body);
}

#[cfg(test)]
mod listing_tests {
    use super::*;

    #[test]
    fn a_folder_with_nothing_on_github_isnt_waited_for() {
        let mut st = State::default();
        assert!(st.coming("/garden", 10.), "not looked at yet");
        let repos = |repos: &[&str]| InFolder { repos: repos.iter().map(|r| r.to_string()).collect(), at: 0., keys: vec!["/garden".into()], parts: None };
        st.folders.push(("/garden".into(), repos(&[])));
        assert!(!st.coming("/garden", 10.), "no repository");
        st.folders[0].1 = repos(&["acme/no-such-repository"]);
        st.repos.insert("acme/no-such-repository".into(), load("acme/no-such-repository"));
        assert!(st.coming("/garden", 10.), "GitHub not asked yet");
        st.repos.get_mut("acme/no-such-repository").unwrap().asked = true;
        assert!(!st.coming("/garden", 10.), "asked: it has none, or didn't say");
        st.repos.get_mut("acme/no-such-repository").unwrap().asked = false;
        st.out = true;
        assert!(!st.coming("/garden", 10.), "signed out");
    }

    /// GitHub's items read, kept, saved and listed as the catalogue sent them before it was typed.
    #[test]
    fn a_pull_request_is_kept_and_listed() {
        let items: Vec<GhItem> = crate::given::parse(
            br#"[{"number": 7, "title": "Fix  the\nthing", "pull_request": {"merged_at": "2026-01-01T00:00:00Z"},
                  "state": "closed", "draft": false, "updated_at": "2026-01-02T00:00:00Z"},
                 {"number": 8, "title": "An issue", "state": "open", "updated_at": "2026-01-03T00:00:00Z"}]"#,
        )
        .unwrap();
        let kept: Vec<Kept> = items.into_iter().map(GhItem::kept).collect();
        let saved = Saved { recent: kept.clone(), open: vec![], etags: BTreeMap::new(), pulls: true };
        let again: Saved = crate::given::parse(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(again.recent, kept);
        let listed = serde_json::to_value(listing("o/r", &kept, &[])).unwrap();
        assert_eq!(
            listed[1],
            serde_json::json!({"surface": "o/r#7", "canonical": "o/r#7", "faint": false, "icon": "pr_merged",
                "what": say("lookup.merged_pull_request", &[]), "summary": "Fix the thing · o/r", "kind": "pr",
                "path": null, "line": null, "label": "7",
                "entry": {"kind": "pr", "hint": null, "sources": [[say("lookup.merged_pull_request", &[]), "o/r"]],
                    "github": {"number": 7, "title": "Fix the thing", "pr": true, "state": "merged", "draft": false,
                        "updated": "2026-01-02T00:00:00Z", "repo": "o/r", "url": "https://github.com/o/r/pull/7"}}})
        );
        assert_eq!(listed[0]["icon"], "issue");
    }
}
