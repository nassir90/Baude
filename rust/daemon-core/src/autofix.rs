//! Auto-fix: a chat's host following the pull request of the chat's branch for it.
//! Turned on (autofix, on true), the host finds the open pull request of the branch checked out in the chat's folder,
//! and every EVERY seconds while it's on reads where it stands. A check newly failing, a merge conflict, or a comment
//! made since (not one the host's gh login made during one of the chat's turns) is sent the chat from Auto-fix,
//! between its turns. It goes off by itself once the pull request is merged or closed. Kept in the chat's meta
//! ("autofix"); listed (Session's autofix) so every head shows it. gh runs off the host's lock.

use std::{
    collections::BTreeSet,
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    server::{Host, Server},
    state::{Session, now},
    wording::{say, say_with},
};

const AGAIN: f64 = 60.0;
const AGAIN_MAX: f64 = 3600.0;
const STOP_AFTER: i64 = 3;
const PAD: f64 = 2.0;
const TURNS_KEPT: usize = 50;
const SEEN_KEPT: usize = 500;
const BODY_MAX: usize = 4000;
const TRUSTED: &[&str] = &["OWNER", "MEMBER", "COLLABORATOR"];
const FAILED: &[&str] = &[
    "FAILURE",
    "ERROR",
    "TIMED_OUT",
    "CANCELLED",
    "ACTION_REQUIRED",
    "STARTUP_FAILURE",
];
const VIEW: &str =
    "number,title,url,state,mergeable,baseRefName,headRefOid,statusCheckRollup,comments,reviews";

static READING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static LOGIN: Mutex<Option<String>> = Mutex::new(None);
/// Notes held for a chat, sent a head just attached once its attach is answered: (when, connection, chat, text).
static HELD: Mutex<Vec<(Instant, u64, String, String)>> = Mutex::new(Vec::new());

fn every() -> f64 {
    std::env::var("BAUDE_AUTOFIX_EVERY")
        .ok()
        .and_then(|e| e.parse::<i64>().ok())
        .filter(|e| *e != 0)
        .unwrap_or(300) as f64
}

/// Why gh couldn't say: it isn't here (its Dep), it's signed out, or anything else.
enum GhFailed {
    Missing(wire::Dep, String),
    SignedOut(String),
    Other(String),
}

impl GhFailed {
    fn said(&self) -> &str {
        match self {
            Self::Missing(_, e) | Self::SignedOut(e) | Self::Other(e) => e,
        }
    }
}

use crate::given::Each;

/// Who gh's signed in as (gh api user), as far as it's read.
#[derive(Default, Deserialize)]
struct SignedIn {
    #[serde(default, deserialize_with = "crate::given::text")]
    login: Option<String>,
}

/// gh's JSON answer, read as T.
fn gh<T: serde::de::DeserializeOwned>(args: &[&str], timeout: u64) -> Result<T, GhFailed> {
    let Some(path) = crate::fixes::gh_path() else {
        return Err(GhFailed::Missing(
            crate::fixes::gh_dep(),
            crate::fixes::gh_missing("autofix.title"),
        ));
    };
    let child = Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| GhFailed::Other(e.to_string()))?;
    let out = crate::fixes::wait_output(child, Duration::from_secs(timeout)).map_err(|_| {
        GhFailed::Other(format!(
            "gh {} {} took over {timeout} s",
            args[0],
            args.get(1).unwrap_or(&"")
        ))
    })?;
    if !out.status.success() {
        let said = if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };
        let said = String::from_utf8_lossy(said);
        let lines: Vec<&str> = said
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if out.status.code() == Some(4) || lines.iter().any(|l| l.contains("gh auth login")) {
            return Err(GhFailed::SignedOut(say("autofix.signed_out", &[])));
        }
        return Err(GhFailed::Other(lines.last().map_or_else(
            || {
                format!(
                    "gh exited with {}",
                    out.status.code().map_or("None".into(), |c| c.to_string())
                )
            },
            |l| (*l).to_owned(),
        )));
    }
    crate::given::parse(&out.stdout).ok_or_else(|| GhFailed::Other("gh's answer isn't JSON".into()))
}

/// A terminal's colour and cursor codes, as a CI log keeps them: their escape itself, or written out as ^[ (as GitHub's
/// logs give them).
static ANSI: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(?:\x1b|\^\[)\[[0-9;?]*[A-Za-z]").unwrap());

/// The most of a failed job's log the chat's sent: its last lines, at most so many characters.
const LOG_LINES: usize = 60;
const LOG_MAX: usize = 4000;

/// (run, job) of a GitHub Actions job's page (…/actions/runs/RUN/job/JOB), as a check's details URL gives it.
fn actions_job(url: &str) -> Option<(String, String)> {
    let rest = &url[url.find("/actions/runs/")? + "/actions/runs/".len()..];
    let mut parts = rest.split(['/', '?', '#']);
    let run = parts.next().filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))?;
    (parts.next()? == "job").then_some(())?;
    let job = parts.next().filter(|j| !j.is_empty() && j.bytes().all(|b| b.is_ascii_digit()))?;
    Some((run.to_owned(), job.to_owned()))
}

/// gh run view --log-failed's lines ("job<TAB>step<TAB>2026-12-16T10:00:00.1234567Z text") as the text they say,
/// their last LOG_LINES, at most LOG_MAX characters (cut from the start); None for none.
fn log_tail(raw: &str) -> Option<String> {
    // (what comes after the job's last error is the runner tidying up: cut there, the error kept)
    let lines: Vec<&str> = raw.lines().collect();
    let end = lines.iter().rposition(|l| l.contains("##[error]")).map_or(lines.len(), |at| at + 1);
    let said: Vec<String> = lines[..end]
        .iter()
        .copied()
        .map(|line| {
            let text = line.splitn(3, '\t').nth(2).unwrap_or(line);
            let text = match text.split_once(' ') {
                Some((stamp, rest)) if stamp.len() >= 20 && stamp.ends_with('Z') && stamp.as_bytes()[4] == b'-' => rest,
                _ => text,
            };
            // (ANSI colours and the runner's ##[group] marks say nothing in a chat)
            let text = ANSI.replace_all(text, "");
            text.trim_start_matches("##[group]").trim_start_matches("##[error]").trim_end().to_owned()
        })
        .filter(|l| !l.trim().is_empty() && l.trim() != "##[endgroup]")
        .collect();
    let mut tail = said[said.len().saturating_sub(LOG_LINES)..].join("\n");
    if tail.chars().count() > LOG_MAX {
        let skip = tail.chars().count() - LOG_MAX;
        tail = format!("…{}", tail.chars().skip(skip).collect::<String>());
    }
    (!tail.trim().is_empty()).then_some(tail)
}

/// How a failed GitHub Actions job's log ends (gh run view --log-failed), or None (not an Actions job, or gh couldn't).
fn failed_log(repo: &str, url: &str) -> Option<String> {
    let (run, job) = actions_job(url)?;
    let path = crate::fixes::gh_path()?;
    let child = Command::new(path)
        .args(["run", "view", &run, "--repo", repo, "--job", &job, "--log-failed"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = crate::fixes::wait_output(child, Duration::from_secs(60)).ok()?;
    out.status.success().then(|| log_tail(&String::from_utf8_lossy(&out.stdout))).flatten()
}

/// The checks of a pull request's view failing now that weren't when it was last read (af's), with their URLs: those
/// whose logs are read (off the host's lock) before it's looked at.
fn newly_failing(af: &Kept, view: &GhView) -> Vec<(String, String)> {
    let head = filled(&view.head_ref_oid);
    view.status_check_rollup
        .iter()
        .filter(|c| FAILED.contains(&upper(if filled(&c.conclusion).is_some() { &c.conclusion } else { &c.state }).as_str()))
        .filter_map(|c| {
            let name = filled(&c.name).or(filled(&c.context)).unwrap_or("?").to_owned();
            let url = filled(&c.details_url).or(filled(&c.target_url)).unwrap_or_default().to_owned();
            let key = format!("{name} {}", head.map_or(url.as_str(), |h| h));
            (!af.failing.contains(&key) && !url.is_empty()).then_some((name, url))
        })
        .collect()
}

/// The logs read for checks found failing (name → how it ends) put in what's found and in what's waiting to be sent.
fn with_logs(found: &mut [Found], waiting: &mut [Found], logs: &[(String, String)]) {
    for f in found.iter_mut().chain(waiting.iter_mut()) {
        if let Found::Check { name, log: log @ None, .. } = f
            && let Some((_, got)) = logs.iter().find(|(n, _)| n == name)
        {
            *log = Some(got.clone());
        }
    }
}

fn login() -> Result<String, GhFailed> {
    if let Some(me) = LOGIN.lock().unwrap().clone() {
        return Ok(me);
    }
    let got: crate::given::Lenient<SignedIn> = gh(&["api", "user"], 30)?;
    let me = got.0.login.ok_or_else(|| GhFailed::Other("gh didn't say who it's signed in as".into()))?;
    *LOGIN.lock().unwrap() = Some(me.clone());
    Ok(me)
}

fn git(cwd: &Path, args: &[&str]) -> String {
    crate::gitread::git_reader()
        .arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// The owner/name of the GitHub repository origin points at.
fn github_repo(top: &Path) -> Option<String> {
    let url = git(top, &["remote", "get-url", "origin"]);
    let at = url.find("github.com")? + "github.com".len();
    let rest = url[at..].strip_prefix([':', '/'])?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '-')
    };
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

impl Kept {
    /// Whether it has something still to send its chat.
    pub(crate) fn owes(&self) -> bool {
        !self.waiting.is_empty()
    }
}

/// What Auto-fix keeps in a chat's file: the pull request it follows, and what it's seen and is to send of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Kept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) writer: Option<crate::agent_access::Writer>,
    pub repo: String,
    pub number: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub error: Option<String>,
    /// Its checks failing now, each "name head".
    #[serde(default)]
    failing: Vec<String>,
    #[serde(default)]
    conflict: bool,
    /// Comments told or its chat's own: "kind:id".
    #[serde(default)]
    seen: Vec<String>,
    /// What's found and still to send its chat.
    #[serde(default)]
    waiting: Vec<Found>,
    /// Its chat's turns (began, ended): its own comments are those made in one.
    #[serde(default)]
    turns: Vec<(f64, f64)>,
    /// When it was turned on (what's older isn't news).
    #[serde(default)]
    since: f64,
    #[serde(default)]
    fails: i64,
    #[serde(default)]
    signed_out: i64,
    /// When its pull request's read next.
    #[serde(default)]
    next: f64,
    /// When what's waiting is tried again, after it couldn't be sent.
    #[serde(default)]
    retry: f64,
}

/// Something new on a pull request for its chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Found {
    Check {
        name: String,
        url: String,
        /// How its failed job's log ends (a GitHub Actions job's: failed_log), so the chat sees why at once.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        log: Option<String>,
    },
    Conflict {
        base: String,
    },
    Comment {
        id: String,
        who: String,
        url: String,
        /// Its body (a trusted author's only).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// A review's state ("changes requested").
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
        /// Not a member's: said, not asked about.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outside: bool,
    },
}

impl Found {
    fn kind(&self) -> &'static str {
        match self {
            Found::Check { .. } => "check",
            Found::Conflict { .. } => "conflict",
            Found::Comment { .. } => "comment",
        }
    }

    fn outside(&self) -> bool {
        matches!(self, Found::Comment { outside: true, .. })
    }
}

/// An id GitHub gives as a number or a text.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum GhId {
    Number(i64),
    Text(String),
}

impl std::fmt::Display for GhId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GhId::Number(n) => write!(f, "{n}"),
            GhId::Text(t) => f.write_str(t),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct GhUser {
    #[serde(default)]
    login: String,
}

/// A pull request as `gh pr list` lists it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPr {
    number: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    head_repository_owner: Option<GhUser>,
}

/// A pull request as `gh pr view --json VIEW` gives it.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhView {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    mergeable: Option<String>,
    #[serde(default)]
    base_ref_name: Option<String>,
    #[serde(default)]
    head_ref_oid: Option<String>,
    #[serde(default, deserialize_with = "crate::given::each")]
    status_check_rollup: Vec<GhCheck>,
    #[serde(default, deserialize_with = "crate::given::each")]
    comments: Vec<GhComment>,
    #[serde(default, deserialize_with = "crate::given::each")]
    reviews: Vec<GhComment>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhCheck {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    context: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    details_url: Option<String>,
    #[serde(default)]
    target_url: Option<String>,
}

/// A comment or review (`gh pr view`'s), or a line's comment (the REST API's, snake_case).
#[derive(Debug, Deserialize)]
struct GhComment {
    id: GhId,
    #[serde(default)]
    body: Option<String>,
    #[serde(default, alias = "createdAt", alias = "submittedAt", alias = "created_at")]
    at: Option<String>,
    #[serde(default, alias = "html_url")]
    url: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default, alias = "user")]
    author: Option<GhUser>,
    #[serde(default, alias = "authorAssociation", alias = "author_association")]
    association: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

fn filled(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|v| !v.is_empty())
}

/// The open pull request of the branch checked out in cwd.
fn find(cwd: &Path) -> Result<Kept, GhFailed> {
    let top = git(cwd, &["rev-parse", "--show-toplevel"]);
    if top.is_empty() {
        return Err(GhFailed::Other(say("host_errors.not_a_repo", &[])));
    }
    let top = Path::new(&top);
    let repo = github_repo(top).ok_or_else(|| GhFailed::Other(say("autofix.not_github", &[])))?;
    let branch = git(top, &["symbolic-ref", "--short", "-q", "HEAD"]);
    if branch.is_empty() {
        return Err(GhFailed::Other(say("autofix.no_branch", &[])));
    }
    let Each(prs): Each<GhPr> = gh(
        &["pr", "list", "--repo", &repo, "--head", &branch, "--state", "open", "--limit", "30", "--json", "number,title,url,headRepositoryOwner"],
        30,
    )?;
    let owner = repo.split('/').next().unwrap_or_default().to_lowercase();
    let Some(p) = prs.into_iter().find(|p| {
        p.head_repository_owner.as_ref().is_some_and(|o| !o.login.is_empty() && o.login.to_lowercase() == owner)
    }) else {
        return Err(GhFailed::Other(say_with("autofix.no_pr", &[("branch", branch.into())])));
    };
    Ok(Kept {
        repo,
        number: p.number,
        url: p.url.unwrap_or_default(),
        title: p.title.unwrap_or_default().chars().take(300).collect(),
        branch,
        ..Default::default()
    })
}

/// What heads are told of it (the wire's AutofixPull).
pub(crate) fn listing(af: &Kept) -> wire::AutofixPull {
    wire::AutofixPull {
        repo: af.repo.clone(),
        number: af.number.into(),
        url: Some(af.url.clone()),
        title: Some(af.title.clone()),
        error: Some(af.error.clone()),
    }
}

/// GitHub's time (2026-11-25T10:00:00Z) as an epoch.
fn when(stamp: Option<&str>) -> Option<f64> {
    let s = stamp?;
    if s.len() != 20 || !s.ends_with('Z') {
        return None;
    }
    crate::search::ref_epoch_str(Some(s))
}

fn mine(at: Option<f64>, turns: &[(f64, f64)]) -> bool {
    at.is_some_and(|at| turns.iter().any(|(a, b)| a - PAD <= at && at <= b + PAD))
}

fn upper(v: &Option<String>) -> String {
    v.as_deref().unwrap_or_default().to_uppercase()
}

/// af after a read: (af as it's kept now, or None once merged or closed; what's new on it).
fn look(af: &Kept, view: &GhView, lines: &[GhComment], at_now: f64, me: Option<&str>, began: Option<f64>) -> (Option<Kept>, Vec<Found>) {
    if matches!(upper(&view.state).as_str(), "MERGED" | "CLOSED") {
        return (None, Vec::new());
    }
    let mut found = Vec::new();
    let mut failing: Vec<String> = Vec::new();
    for c in &view.status_check_rollup {
        let name = filled(&c.name).or(filled(&c.context)).unwrap_or("?").to_owned();
        let failed = FAILED.contains(&upper(if filled(&c.conclusion).is_some() { &c.conclusion } else { &c.state }).as_str());
        let url = filled(&c.details_url).or(filled(&c.target_url)).unwrap_or_default().to_owned();
        let head = filled(&view.head_ref_oid).map_or_else(|| url.clone(), str::to_owned);
        let key = format!("{name} {head}");
        if failed && !failing.contains(&key) {
            failing.push(key.clone());
            if !af.failing.contains(&key) {
                found.push(Found::Check { name, url, log: None });
            }
        }
    }
    let conflict = upper(&view.mergeable) == "CONFLICTING";
    if conflict && !af.conflict {
        found.push(Found::Conflict { base: view.base_ref_name.clone().unwrap_or_default() });
    }
    let mut seen: BTreeSet<String> = af.seen.iter().cloned().collect();
    let mut said: Vec<String> = Vec::new();
    let held: Vec<&str> = af
        .waiting
        .iter()
        .filter_map(|f| match f {
            Found::Comment { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut turns = af.turns.clone();
    if let Some(began) = began {
        turns.push((began, at_now + 60.0));
    }
    let comments = view
        .comments
        .iter()
        .map(|c| ("comment", c))
        .chain(view.reviews.iter().map(|c| ("review", c)))
        .chain(lines.iter().map(|c| ("line", c)));
    for (kind, c) in comments {
        let cid = format!("{kind}:{}", c.id);
        let at = when(c.at.as_deref());
        if seen.contains(&cid) || held.contains(&cid.as_str()) || at.is_none_or(|at| at < af.since - PAD) {
            continue;
        }
        let body = c.body.as_deref().unwrap_or_default().trim().to_owned();
        let state = upper(&c.state);
        if kind == "review" && body.is_empty() && state != "CHANGES_REQUESTED" {
            continue;
        }
        let who = c.author.as_ref().map(|a| a.login.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| "?".into());
        if me.is_some_and(|me| !me.is_empty() && who == me) && mine(at, &turns) {
            seen.insert(cid.clone());
            said.push(cid);
            continue;
        }
        let trusted = TRUSTED.contains(&upper(&c.association).as_str());
        found.push(Found::Comment {
            id: cid,
            who,
            url: c.url.clone().unwrap_or_default(),
            body: trusted.then(|| body.chars().take(BODY_MAX).collect()),
            path: c.path.clone().filter(|p| trusted && kind == "line" && !p.is_empty()),
            state: (trusted && kind == "review").then(|| state.to_lowercase().replace('_', " ")),
            outside: !trusted,
        });
    }
    let mut kept = af.clone();
    kept.seen.extend(said);
    let skip = kept.seen.len().saturating_sub(SEEN_KEPT);
    kept.seen.drain(..skip);
    kept.failing = failing;
    kept.conflict = conflict;
    kept.title = filled(&view.title).map_or_else(|| af.title.clone(), str::to_owned).chars().take(300).collect();
    kept.url = filled(&view.url).map_or_else(|| af.url.clone(), str::to_owned);
    kept.error = None;
    kept.fails = 0;
    kept.signed_out = 0;
    kept.next = at_now + every();
    kept.waiting.extend(found.iter().cloned());
    (Some(kept), found)
}

/// The message the chat's sent: what needs fixing on its pull request.
fn told(af: &Kept, found: &[Found]) -> String {
    let asks: Vec<&Found> = found.iter().filter(|f| !f.outside()).collect();
    let at = [("number", af.number.into()), ("repo", (&af.repo).into())];
    let mut lines = vec![say(if asks.is_empty() { "autofix.about" } else { "autofix.intro" }, &at), String::new()];
    for f in found {
        match f {
            Found::Check { name, url, log } => {
                let name = ("name", crate::wording::Arg::from(name));
                lines.push(format!(
                    "- {}",
                    if url.is_empty() {
                        say_with("autofix.failing", &[name])
                    } else {
                        say_with("autofix.failing_at", &[name, ("url", url.into())])
                    }
                ));
                if let Some(log) = log.as_deref().filter(|l| !l.trim().is_empty()) {
                    lines.push(format!("  {}", say("autofix.failing_log", &[])));
                    lines.push("  ```".into());
                    lines.extend(log.lines().map(|l| format!("  {l}")));
                    lines.push("  ```".into());
                }
            }
            Found::Conflict { base } => {
                let base = if base.is_empty() { "main" } else { base };
                lines.push(format!("- {}", say_with("autofix.conflict", &[("base", base.into())])));
            }
            Found::Comment { .. } => {}
        }
    }
    for f in &asks {
        let Found::Comment { who, url, body, path, state, .. } = f else {
            continue;
        };
        let who = ("who", crate::wording::Arg::from(who));
        let head = if let Some(state) = state.as_deref().filter(|s| !s.is_empty()) {
            say_with("autofix.review", &[who, ("state", state.into())])
        } else if let Some(path) = path.as_deref().filter(|p| !p.is_empty()) {
            say_with("autofix.comment_on", &[who, ("path", path.into())])
        } else {
            say_with("autofix.comment", &[who])
        };
        let url = if url.is_empty() { String::new() } else { format!(" {url}") };
        lines.extend([String::new(), head + &url]);
        lines.extend(crate::text::splitlines(body.as_deref().unwrap_or_default()).into_iter().map(|l| format!("> {l}")));
    }
    let outside: Vec<&str> = found
        .iter()
        .filter_map(|f| match f {
            Found::Comment { who, outside: true, .. } => Some(who.as_str()),
            _ => None,
        })
        .collect();
    if !outside.is_empty() {
        if lines.last().is_some_and(|l| !l.is_empty()) {
            lines.push(String::new());
        }
        lines.extend(outside.iter().map(|who| format!("- {}", say_with("autofix.outside", &[("who", who.into())]))));
    }
    if !asks.is_empty() {
        lines.extend([String::new(), say("autofix.ask", &[])]);
    }
    lines.join("\n")
}

/// A turn of the chat's is over (began then): kept, to tell its own comments on the pull request by.
pub(crate) fn turn_over(session: &mut Session, at_now: f64) {
    let Some(began) = session.turn_began else {
        return;
    };
    let Some(af) = session.meta.autofix.as_mut() else {
        return;
    };
    let skip = af.turns.len().saturating_sub(TURNS_KEPT - 1);
    af.turns.drain(..skip);
    af.turns.push((began, at_now));
}

fn sender(server: &Server) -> wire::Sender {
    server.sender(wire::SenderKind::Host, say("autofix.title", &[]))
}

/// A note in the chat (a system message its apps show as one): to those viewing it now, else held for the next.
fn note(server: &Server, session: &mut Session, said: &str) {
    if session.viewers.is_empty() {
        session.meta.autofix_note = Some(said.to_owned());
        return;
    }
    let sid = session.session_id().to_owned();
    for conn in session.viewers.keys() {
        server.send(*conn, crate::server::own(&sid, &crate::agentmsg::out::Out::System(crate::agentmsg::out::System::Informational { content: said.to_string() })));
    }
}

/// A note held for the chat sent conn, just attached, once its attach is answered.
pub(crate) fn held(server: &Server, session: &mut Session, conn: u64) {
    let Some(said) = session.meta.autofix_note.take() else {
        return;
    };
    if said.is_empty() {
        return;
    }
    let _ = session.save(&server.dir);
    HELD.lock().unwrap().push((Instant::now() + Duration::from_millis(500), conn, session.session_id().to_owned(), said));
}

/// What's waiting for the chat sent it, as a message from Auto-fix.
fn send(server: &mut Server, sid: &str) {
    let Some(af) = server.sessions.get(sid).and_then(|s| s.meta.autofix.clone()) else {
        return;
    };
    // (its subscription out: kept till it's back, as its own queue is)
    if af.waiting.is_empty() || server.sessions.get(sid).is_some_and(|s| crate::sessions::queue_paused(&server.dir, s)) {
        return;
    }
    let message = json!({"type": "user", "uuid": uuid::Uuid::new_v4().to_string(),
                         "message": {"role": "user", "content": told(&af, &af.waiting)}});
    let from = sender(server);
    let Some(destination) = server.sessions.get(sid) else { return };
    let sent = af.writer.as_ref().unwrap_or(&crate::agent_access::Writer::Unknown)
        .check(server, destination, true)
        .map_err(crate::agent_access::reason)
        .and_then(|_| crate::sessions::take_input(server, sid, message, Some(from)));
    let Some(session) = server.sessions.get_mut(sid) else {
        return;
    };
    let Some(af) = session.meta.autofix.as_mut() else {
        return;
    };
    if let Err(e) = sent {
        eprintln!("baude-server: auto-fix of {sid} couldn't be sent: {e}");
        af.error = Some(e);
        af.retry = now() + AGAIN;
        return;
    }
    let told: Vec<String> = af
        .waiting
        .drain(..)
        .filter_map(|f| match f {
            Found::Comment { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    af.seen.extend(told);
    let skip = af.seen.len().saturating_sub(SEEN_KEPT);
    af.seen.drain(..skip);
    af.retry = 0.0;
    let _ = session.save(&server.dir);
}

/// Each chat's Auto-fix whose pull request's due read (each on a thread of its own), and what's waiting sent to each
/// that's between turns.
fn due(host: &Host, server: &mut Server) {
    let at_now = now();
    let mut reads = Vec::new();
    let sids: Vec<String> = server.sessions.keys().cloned().collect();
    for sid in sids {
        let Some(s) = server.sessions.get(&sid) else {
            continue;
        };
        let Some(af) = s.meta.autofix.clone() else {
            continue;
        };
        if s.deleting.is_some() || s.meta.archived || s.meta.desktop {
            continue;
        }
        if !af.waiting.is_empty() && !s.busy && af.retry <= at_now {
            send(server, &sid);
        }
        let mut reading = READING.lock().unwrap();
        if reading.contains(&sid) {
            continue;
        }
        if af.next <= at_now {
            reading.insert(sid.clone());
            reads.push((sid, af));
        }
    }
    for (sid, af) in reads {
        let host = host.clone();
        tokio::task::spawn_blocking(move || read(&host, &sid, &af));
    }
}

/// A chat's pull request read, and what's new on it kept to send (sent at once, if the chat's between turns).
fn read(host: &Host, sid: &str, af: &Kept) {
    let number = af.number.to_string();
    let repo = af.repo.clone();
    let got = (|| {
        let me = login()?;
        let crate::given::Lenient(view): crate::given::Lenient<GhView> =
            gh(&["pr", "view", &number, "--repo", &repo, "--json", VIEW], 30)?;
        let Each(lines): Each<GhComment> =
            gh(&["api", &format!("repos/{repo}/pulls/{number}/comments?per_page=100&sort=created&direction=desc")], 30)?;
        // (a check newly failing: how its job's log ends, read now, off the lock, at most a few)
        let logs: Vec<(String, String)> = newly_failing(af, &view)
            .into_iter()
            .take(3)
            .filter_map(|(name, url)| failed_log(&repo, &url).map(|log| (name, log)))
            .collect();
        Ok::<_, GhFailed>((me, view, lines, logs))
    })();
    let mut server = host.lock().unwrap();
    READING.lock().unwrap().remove(sid);
    let at_now = now();
    let Some(mut session) = server.sessions.remove(sid) else {
        return;
    };
    let Some(have) = session.meta.autofix.clone().filter(|h| (&h.repo, h.number) == (&af.repo, af.number)) else {
        server.sessions.insert(sid.to_owned(), session);
        return;
    };
    if session.deleting.is_some() {
        server.sessions.insert(sid.to_owned(), session);
        return;
    }
    let mut send_now = false;
    match got {
        Err(e) => {
            let fails = have.fails + 1;
            let signed_out = if matches!(e, GhFailed::SignedOut(_)) { have.signed_out + 1 } else { 0 };
            eprintln!("baude-server: auto-fix of {sid}: {}", e.said());
            if signed_out >= STOP_AFTER {
                session.meta.autofix = None;
                note(&server, &mut session, &say_with("autofix.stopped", &[("why", e.said().into())]));
            } else {
                session.meta.autofix = Some(Kept {
                    error: Some(e.said().to_owned()),
                    fails,
                    signed_out,
                    next: at_now + (AGAIN * 2f64.powi(fails as i32 - 1)).min(AGAIN_MAX),
                    ..have.clone()
                });
            }
        }
        Ok((me, view, lines, logs)) => {
            let began = if session.busy { session.turn_began } else { None };
            let (mut kept, mut found) = look(&have, &view, &lines, at_now, Some(&me), began);
            if let Some(kept) = kept.as_mut() {
                with_logs(&mut found, &mut kept.waiting, &logs);
            }
            match kept {
                None => {
                    session.meta.autofix = None;
                    eprintln!(
                        "baude-server: auto-fix of {sid}: #{number} is {}, off",
                        view.state.as_deref().unwrap_or_default().to_lowercase()
                    );
                }
                Some(kept) => {
                    session.meta.autofix = Some(kept);
                    if !found.is_empty() {
                        let kinds: Vec<&str> = found.iter().map(Found::kind).collect();
                        eprintln!("baude-server: auto-fix of {sid}: new on #{number}: {}", kinds.join(", "));
                        send_now = !session.busy;
                    }
                }
            }
        }
    }
    let _ = session.save(&server.dir);
    let changed = session.meta.autofix.as_ref().map(listing) != Some(listing(&have));
    server.sessions.insert(sid.to_owned(), session);
    if send_now {
        send(&mut server, sid);
    }
    if changed {
        server.dirty = true;
    }
}

/// The watch: due chats read, held notes sent, every half second.
pub(crate) fn start(host: &Host) {
    let host = host.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let mut server = host.lock().unwrap();
            if server.stopped.is_set() {
                return;
            }
            let ready: Vec<(u64, String, String)> = {
                let mut held = HELD.lock().unwrap();
                let at = Instant::now();
                let (ready, later): (Vec<_>, Vec<_>) = held.drain(..).partition(|h| h.0 <= at);
                *held = later;
                ready.into_iter().map(|(_, c, s, t)| (c, s, t)).collect()
            };
            for (conn, sid, said) in ready {
                server.send(conn, crate::server::own(&sid, &crate::agentmsg::out::Out::System(crate::agentmsg::out::System::Informational { content: said.to_string() })));
            }
            due(&host, &mut server);
        }
    });
}

/// autofix {session, on?}: a chat's Auto-fix turned on or off, or as it is; on a thread of its own, as git and gh take
/// a while.
pub(crate) fn op(host: &Host, server: &Server, conn: u64, a: &wire::Autofix) -> Option<baude_wire::Outgoing> {
    let sid = a.session.clone();
    let on = a.on;
    let req = Some(a.req.clone().flatten());
    let fail = {
        let req = req.clone();
        move |e: String, missing: Option<wire::Dep>| -> baude_wire::Outgoing {
            wire::Error { req: req.clone(), error: e, plain: Some(true), missing, ..Default::default() }.into()
        }
    };
    let Some(session) = server.sessions.get(&sid) else {
        return Some(fail(format!("no session {sid}"), None));
    };
    if on != Some(false) && session.meta.desktop {
        return Some(fail(say("autofix.not_desktop", &[]), None));
    }
    let writer = crate::agent_access::Writer::from_connection(server, conn);
    if on == Some(true) && let Err(cap) = writer.check(server, session, true) {
        return Some(crate::agent_access::refusal(server, req, cap).into());
    }
    let cwd = session.meta.cwd.clone();
    let host = host.clone();
    tokio::task::spawn_blocking(move || {
        let pr = (on == Some(true)).then(|| find(Path::new(&cwd)));
        let mut guard = host.lock().unwrap();
        let server = &mut *guard;
        let answer = match pr {
            Some(Err(GhFailed::Missing(dep, e))) => fail(e, Some(dep)),
            Some(Err(e)) => fail(e.said().to_owned(), None),
            pr => match server.sessions.get_mut(&sid).filter(|s| s.deleting.is_none()) {
                None => fail(format!("no session {sid}"), None),
                Some(s) => {
                    if let Some(Ok(pr)) = pr {
                        let same = s.meta.autofix.as_ref().is_some_and(|af| (&af.repo, af.number) == (&pr.repo, pr.number));
                        if !same {
                            let at = now();
                            s.meta.autofix = Some(Kept { since: at, next: at, ..pr });
                        }
                        if let Some(af) = s.meta.autofix.as_mut() {
                            af.writer = Some(writer);
                        }
                    } else if on == Some(false) {
                        s.meta.autofix = None;
                    }
                    let listed = s.meta.autofix.as_ref().map(listing);
                    if on.is_some() {
                        let _ = s.save(&server.dir);
                        server.dirty = true;
                    }
                    wire::AutofixReply { req, session: sid.clone(), autofix: Some(listed), ..Default::default() }.into()
                }
            },
        };
        server.send(conn, answer);
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_jobs_log_is_found_by_its_page_and_said_by_its_end() {
        assert_eq!(
            actions_job("https://github.com/o/r/actions/runs/123/job/456?pr=7"),
            Some(("123".into(), "456".into()))
        );
        assert_eq!(actions_job("https://github.com/o/r/actions/runs/123"), None);
        assert_eq!(actions_job("https://ci.example.com/build/9"), None);
        let raw = "build\tRun cargo test\t2026-12-16T10:00:00.1234567Z ##[group]Run cargo test\n\
                   build\tRun cargo test\t2026-12-16T10:00:01.0000000Z \x1b[31merror[E0308]\x1b[0m: mismatched types\n\
                   build\tRun cargo test\t2026-12-16T10:00:01.5000000Z ^[[1m^[[93mwarning^[[0m: build failed\n\
                   build\tRun cargo test\t2026-12-16T10:00:02.0000000Z ##[endgroup]\n\
                   build\tRun cargo test\t2026-12-16T10:00:03.0000000Z ##[error]Process completed with exit code 101.\n";
        assert_eq!(
            log_tail(raw).as_deref(),
            Some("Run cargo test\nerror[E0308]: mismatched types\nwarning: build failed\nProcess completed with exit code 101.")
        );
        let long: String = (0..200).map(|i| format!("j\ts\t2026-12-16T10:00:00.0000000Z line {i}\n")).collect();
        let tail = log_tail(&long).unwrap();
        assert_eq!(tail.lines().count(), LOG_LINES);
        assert!(tail.ends_with("line 199"));
        assert_eq!(log_tail("\n\n"), None);
        // (the runner's tidying after the error left out)
        let tidied = format!("{raw}j\tUNKNOWN STEP\t2026-12-16T10:00:04.0000000Z Cleaning up orphan processes\n");
        assert!(log_tail(&tidied).unwrap().ends_with("exit code 101."));
    }

    #[test]
    fn a_failing_checks_log_is_told_with_it() {
        let af: Kept = serde_json::from_value(serde_json::json!({"number": 7, "repo": "o/r"})).unwrap();
        let found = vec![Found::Check { name: "test".into(), url: "u".into(), log: Some("error: boom".into()) }];
        let said = told(&af, &found);
        assert!(said.contains("Check failing: test (u)"), "{said}");
        assert!(said.contains("  ```\n  error: boom\n  ```"), "{said}");
        let mut waiting = vec![Found::Check { name: "test".into(), url: "u".into(), log: None }];
        let mut found = waiting.clone();
        with_logs(&mut found, &mut waiting, &[("test".into(), "tail".into())]);
        assert!(matches!(&found[0], Found::Check { log: Some(l), .. } if l == "tail"));
        assert!(matches!(&waiting[0], Found::Check { log: Some(_), .. }));
    }

    /// A read of a pull request: a failing check, a conflict, a member's review and an outsider's comment are news;
    /// the chat's own comment, made in its turn, and what's been seen aren't; a check still failing isn't twice.
    #[test]
    fn whats_new_on_a_pull_request() {
        let af = Kept { repo: "o/r".into(), number: 7, since: 0.0, seen: vec!["comment:1".into()], ..Default::default() };
        let view: GhView = serde_json::from_value(json!({
            "state": "OPEN", "mergeable": "CONFLICTING", "baseRefName": "main", "headRefOid": "abc",
            "statusCheckRollup": [{"name": "ci", "conclusion": "FAILURE", "detailsUrl": "u"}, {"context": "ok", "state": "SUCCESS"}],
            "comments": [
                {"id": 1, "body": "seen", "createdAt": "2026-11-25T10:00:00Z", "author": {"login": "x"}},
                {"id": 2, "body": "mine", "createdAt": "2026-11-25T10:00:00Z", "author": {"login": "me"}},
                {"id": 3, "body": "hey", "createdAt": "2026-11-25T10:00:00Z", "author": {"login": "stranger"}, "authorAssociation": "NONE"}
            ],
            "reviews": [{"id": "r", "body": "", "state": "CHANGES_REQUESTED", "submittedAt": "2026-11-25T10:00:00Z",
                         "author": {"login": "boss"}, "authorAssociation": "OWNER"}]
        }))
        .unwrap();
        let at = crate::search::ref_epoch_str(Some("2026-11-25T10:00:00Z")).unwrap();
        let (kept, found) = look(&af, &view, &[], at + 10.0, Some("me"), Some(at - 5.0));
        let kinds: Vec<&str> = found.iter().map(Found::kind).collect();
        assert_eq!(kinds, ["check", "conflict", "comment", "comment"]);
        assert!(found.iter().any(|f| matches!(f, Found::Comment { who, outside: true, body: None, .. } if who == "stranger")));
        assert!(found.iter().any(|f| matches!(f, Found::Comment { state: Some(s), .. } if s == "changes requested")));
        let kept = kept.unwrap();
        assert!(kept.seen.contains(&"comment:2".to_owned()));
        assert_eq!(kept.failing, ["ci abc"]);
        let (_, again) = look(&kept, &view, &[], at + 20.0, Some("me"), None);
        assert!(again.iter().all(|f| !matches!(f, Found::Check { .. } | Found::Conflict { .. })));
        let said = told(&kept, &found);
        assert!(said.contains("ci") && said.contains("boss") && said.contains("stranger"));
        assert_eq!(serde_json::from_value::<Kept>(json!(kept)).unwrap(), kept);
    }
}
