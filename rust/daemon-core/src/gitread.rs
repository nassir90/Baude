//! What the Git page reads with git and gh: the
//! log, the branches to choose from and their order, a branch's parent, a commit's card, what a chat's commands did
//! to git, the pull requests its replies name, where each pull request stands (PULLS) and whether gh is signed in.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use baude_wire::{
    Integer,
    types::{Branch, Commit, GitFound, GitParent, GitWho, PullInfo},
};
use regex::Regex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::filelines::FileLines;
use crate::{
    gitstamp, procs,
    state::{now, real, xdg},
    wording,
};

pub(crate) const GIT_LOG_LIMIT: usize = 50;
const GIT_FIND_LIMIT: usize = 5000;
const GIT_REMOTES_LISTED: usize = 300;
const GIT_BASES_READ: usize = 3;
const PULLS_FRESH_S: f64 = 120.0;
const PULLS_LIMIT: u32 = 100;
const PULLS_FIELDS: &str =
    "number,title,state,isDraft,reviewDecision,headRefName,isCrossRepository,url";
const GITHUB_TIMEOUT_S: u64 = 30;
const GITHUB_LOOK_S: f64 = 60.0;
const GITHUB_OUT_S: f64 = 300.0;
const GITHUB_GONE_S: f64 = 1800.0;
const AVATAR_LIST_KEEP: f64 = 600.0;
const AVATAR_QUIET: f64 = 300.0;
const AVATAR_ASK: u32 = 40;
const GIT_FMT: &str = "%x1e%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%ct%x1f%D%x1f%s%x1f%b%x1f";

macro_rules! regex {
    ($pattern:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($pattern).expect("pattern"))
    }};
}

/// git, to read a repository with: nothing the repository's own config names is run to do it (whoever may write in its
/// folder may write that). What fetches or commits for its user is run as they'd run it.
pub(crate) fn git_reader() -> Command {
    reader_with(&[])
}

/// git status in a checkout. It reads changed files through the filters git's told of (LFS's): this machine's own are
/// run, and none that only the repository names. What's changed inside a submodule isn't looked for, as git would do it
/// by that one's own config.
pub(crate) fn status(top: &Path, args: &[&str], timeout: u64) -> Option<String> {
    let limit = Duration::from_secs(timeout);
    let listed = ["config", "--show-scope", "--includes", "-z", "--get-regexp", r"^filter\."];
    let said = procs::run(git_reader().arg("-C").arg(top).args(listed), None, Some(limit)).ok()?;
    // (1: there are none)
    if !matches!(said.returncode(), 0 | 1) {
        return None;
    }
    let off = own_filters(&String::from_utf8_lossy(&said.stdout));
    let mut cmd = reader_with(&off);
    cmd.arg("-C").arg(top).args(["status", "--ignore-submodules=dirty"]).args(args);
    let out = procs::run(&mut cmd, None, Some(limit)).ok()?;
    (out.returncode() == 0).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What undoes a repository's own say in the filters, from git config's list of them (each its scope, then its key and
/// value): each as this machine's config has it, or off.
fn own_filters(listed: &str) -> Vec<(String, String)> {
    let mut machines: HashMap<&str, &str> = HashMap::new();
    let mut theirs: Vec<&str> = Vec::new();
    let fields: Vec<&str> = listed.split('\0').collect();
    for pair in fields.chunks_exact(2) {
        // (a key with no value: true)
        let (key, value) = pair[1].split_once('\n').unwrap_or((pair[1], "true"));
        if matches!(pair[0], "system" | "global") {
            machines.insert(key, value);
        } else if pair[0] != "command" {
            theirs.push(key);
        }
    }
    let off = |key: &str| if key.ends_with(".required") { "false" } else { "" };
    theirs.into_iter().map(|key| (key.to_owned(), machines.get(key).copied().unwrap_or(off(key)).to_owned())).collect()
}

fn reader_with(more: &[(String, String)]) -> Command {
    let mut cmd = Command::new(git_exe());
    let own = [("core.fsmonitor", "false"), ("core.hooksPath", "/dev/null"), ("protocol.ext.allow", "never")];
    let set: Vec<(&str, &str)> = own.into_iter().chain(more.iter().map(|(k, v)| (k.as_str(), v.as_str()))).collect();
    cmd.env("GIT_CONFIG_COUNT", set.len().to_string()).env("GIT_OPTIONAL_LOCKS", "0");
    for (i, (key, value)) in set.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key).env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    cmd
}

/// The git to run: on PATH, or macOS's developer tools' own rather than /usr/bin/git's stand-in.
pub(crate) fn git_exe() -> String {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let mut path = crate::deps::which("git")
            .map_or("git".to_owned(), |p| p.to_string_lossy().into_owned());
        if cfg!(target_os = "macos") && path == "/usr/bin/git" {
            let found = procs::run(
                Command::new("xcrun").args(["--find", "git"]),
                None,
                Some(Duration::from_secs(10)),
            )
            .ok()
            .map(|o| str::trim(&String::from_utf8_lossy(&o.stdout)).to_owned())
            .unwrap_or_default();
            if !found.is_empty() && crate::deps::which(&found).is_some() {
                path = found;
            }
        }
        path
    })
    .clone()
}

/// git's output, or None if it failed, timed out or git isn't there; legacy_option: tried again
/// without it if git says it's an unrecognized argument.
pub(crate) fn git(
    cwd: &str,
    args: &[&str],
    timeout: u64,
    legacy_option: Option<&str>,
) -> Option<String> {
    git_ok(cwd, args, timeout, legacy_option, &[0])
}

pub(crate) fn git_ok(
    cwd: &str,
    args: &[&str],
    timeout: u64,
    legacy: Option<&str>,
    ok: &[i32],
) -> Option<String> {
    git_given(cwd, args, timeout, legacy, ok, None)
}

fn git_given(
    cwd: &str,
    args: &[&str],
    timeout: u64,
    legacy: Option<&str>,
    ok: &[i32],
    input: Option<&[u8]>,
) -> Option<String> {
    if !Path::new(cwd).is_dir() {
        return None;
    }
    let out = procs::run(
        git_reader().arg("-C").arg(cwd).args(args),
        input,
        Some(Duration::from_secs(timeout)),
    )
    .ok()?;
    if !ok.contains(&out.returncode()) {
        if let Some(legacy) = legacy
            && out.returncode() == 128
            && out.stderr.split(|b| *b == b'\n').next()
                == Some(format!("fatal: unrecognized argument: {legacy}").as_bytes())
        {
            let fewer: Vec<&str> = args.iter().copied().filter(|a| *a != legacy).collect();
            return git_given(cwd, &fewer, timeout, None, ok, input);
        }
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn text_of(value: Option<String>) -> String {
    value.unwrap_or_default()
}

fn stripped(value: Option<String>) -> String {
    str::trim(&value.unwrap_or_default()).to_owned()
}

fn int_of(text: &str) -> i64 {
    crate::text::parse_int(text).unwrap_or(0)
}

/// A `gh` call's JSON answer, read as T, or None if gh is missing, offline, says no or answers something else.
pub(crate) fn gh_json<T: DeserializeOwned>(args: &[&str]) -> Option<T> {
    let gh = gh_path()?;
    let out = procs::run(Command::new(gh).args(args), None, Some(Duration::from_secs(20))).ok()?;
    if out.returncode() != 0 {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

/// A number gh gives as a number or its digits.
pub(crate) fn int_or_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => crate::text::parse_int(&s),
        _ => None,
    })
}

/// The gh CLI, or None: BAUDE_GH (empty: none), else on PATH or Homebrew's.
pub(crate) fn gh_path() -> Option<String> {
    if let Some(gh) = env::var_os("BAUDE_GH") {
        let gh = gh.to_string_lossy().into_owned();
        return (!gh.is_empty()).then_some(gh);
    }
    crate::deps::which("gh")
        .or_else(|| {
            ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"]
                .iter()
                .map(PathBuf::from)
                .find(|p| crate::deps::which(&p.to_string_lossy()).is_some())
        })
        .map(|p| p.to_string_lossy().into_owned())
}

/// What was read of a repository, kept while its files stand as they did (gitstamp): the last few read, by what was
/// asked.
struct Kept<K, V>(Mutex<Vec<(K, V)>>);

impl<K: PartialEq, V: Clone> Kept<K, V> {
    const MOST: usize = 32;

    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn get(&self, key: &K) -> Option<V> {
        let mut kept = self.0.lock().unwrap();
        let at = kept.iter().position(|(k, _)| k == key)?;
        let found = kept.remove(at);
        let value = found.1.clone();
        kept.push(found);
        Some(value)
    }

    fn put(&self, key: K, value: V) {
        let mut kept = self.0.lock().unwrap();
        kept.retain(|(k, _)| *k != key);
        if kept.len() >= Self::MOST {
            kept.remove(0);
        }
        kept.push((key, value));
    }
}

/// The repository's top folder that folder is in, or None.
pub(crate) fn top_of(folder: &str) -> Option<String> {
    static TOPS: Kept<(String, gitstamp::Place), String> = Kept::new();
    let key = gitstamp::find(Path::new(folder)).map(|p| (folder.to_owned(), p));
    if let Some(top) = key.as_ref().and_then(|k| TOPS.get(k)) {
        return Some(top);
    }
    let top = stripped(git(folder, &["rev-parse", "--show-toplevel"], 20, None));
    if top.is_empty() {
        return None;
    }
    if let Some(key) = key {
        TOPS.put(key, top.clone());
    }
    Some(top)
}

/// owner/name of the GitHub repository `origin` points at, if it does.
pub(crate) fn github_repo(top: &str) -> Option<String> {
    static REPOS: Kept<(gitstamp::Place, u64), Option<String>> = Kept::new();
    let key = gitstamp::find(Path::new(top)).map(|p| (p.clone(), p.config()));
    if let Some(repo) = key.as_ref().and_then(|k| REPOS.get(k)) {
        return repo;
    }
    let url = stripped(git(top, &["remote", "get-url", "origin"], 20, None));
    let repo = regex!(r"github\.com[:/]([\w.-]+)/([\w.-]+?)(?:\.git)?/?$")
        .captures(&url)
        .map(|m| format!("{}/{}", &m[1], &m[2]));
    if let Some(key) = key {
        REPOS.put(key, repo.clone());
    }
    repo
}

/// Every remote fetched, true if it went: never a password asked, given up on after a minute.
pub(crate) fn git_fetch(top: &str) -> bool {
    let mut cmd = Command::new(git_exe());
    cmd.args(["-C", top, "fetch", "--all", "--quiet"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GCM_INTERACTIVE", "never");
    crate::platform::detach_std(&mut cmd);
    procs::run(&mut cmd, None, Some(Duration::from_secs(60))).is_ok_and(|o| o.returncode() == 0)
}

/// What the log and a card call a commit: its subject, but a GitHub merge of a pull request by #n and its name.
pub(crate) fn git_title(subject: &str, body: &str) -> String {
    let Some(m) =
        regex!(r"^Merge pull request #(\d+) from (?:[^\s/]+/(\S+)|.+)$").captures(subject)
    else {
        return subject.to_owned();
    };
    let name = crate::text::splitlines(body)
        .into_iter()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let trailer = regex!(
        r"(?i)^(co-authored|signed-off|reviewed|tested|acked|reported|suggested|helped)-by: "
    );
    if !name.is_empty() && !trailer.is_match(name) {
        return format!("#{} {name}", &m[1]);
    }
    match m.get(2) {
        Some(branch) => format!("#{} {}", &m[1], branch.as_str()),
        None => subject.to_owned(),
    }
}

/// The records of a git log in _GIT_FMT: split where \x1e is followed by a hash and \x1f.
fn records(out: &str) -> Vec<&str> {
    let mut starts = Vec::new();
    let bytes = out.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == 0x1e {
            let run = bytes[i + 1..]
                .iter()
                .take_while(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
                .count();
            if (40..=64).contains(&run) && bytes.get(i + 1 + run) == Some(&0x1f) {
                starts.push(i);
            }
        }
    }
    let mut out_records = Vec::new();
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(out.len());
        out_records.push(&out[start + 1..end]);
    }
    out_records
}

fn refs_of(field: &str) -> Vec<String> {
    field.split(',').map(str::trim).filter(|r| !r.is_empty()).map(str::to_owned).collect()
}

/// Who a commit's message says made it with its author (its Co-Authored-By lines), each once.
fn co_authors(message: &str, author: &str) -> Vec<GitWho> {
    let mut found: Vec<GitWho> = Vec::new();
    for line in regex!(r"(?im)^[ \t]*co-authored-by:[ \t]*([^<\r\n]*?)[ \t]*<([^<>\s]+)>[ \t]*\r?$").captures_iter(message) {
        let same = |email: &str| email.eq_ignore_ascii_case(&line[2]);
        if !same(author) && !found.iter().any(|w| w.email.as_deref().is_some_and(same)) {
            // (one without a name goes by their email)
            let name = if line[1].is_empty() { &line[2] } else { &line[1] };
            found.push(GitWho { name: Some(name.to_owned()), email: Some(line[2].to_owned()) });
        }
    }
    found
}

/// Commits reachable from revs, newest first (date order), with what each changed against its first parent.
pub(crate) fn git_log(top: &str, revs: &[String], limit: usize, skip: usize, first_parent: bool) -> Vec<Commit> {
    let (max, skipped, format) =
        (format!("--max-count={limit}"), format!("--skip={skip}"), format!("--format={GIT_FMT}"));
    let mut args: Vec<&str> = vec!["log", "--no-ext-diff", "--no-textconv", "--date-order", &max, &skipped, &format];
    if first_parent {
        args.push("--first-parent");
    }
    args.extend(revs.iter().map(String::as_str));
    args.push("--");
    let out = text_of(git(top, &args, 60, None));
    let mut commits = Vec::new();
    for rec in records(&out) {
        let f: Vec<&str> = rec.split('\x1f').collect();
        if f.len() < 10 {
            continue;
        }
        commits.push(Commit {
            sha: Some(f[0].to_owned()),
            parents: Some(f[1].split_whitespace().map(str::to_owned).collect()),
            author: Some(f[2].to_owned()),
            email: Some(f[3].to_owned()),
            at: Some(int_of(f[4]).into()),
            ct: Some(int_of(f[5]).into()),
            refs: Some(refs_of(f[6])),
            subject: Some(f[7].to_owned()),
            title: Some(git_title(f[7], f[8])),
            co: Some(co_authors(f[8], f[3])).filter(|co| !co.is_empty()),
            ..Default::default()
        });
    }
    let stats = git_stats(top, &commits);
    for (c, [files, added, removed]) in commits.iter_mut().zip(stats) {
        (c.files, c.added, c.removed) = (Some(files.into()), Some(added.into()), Some(removed.into()));
    }
    commits
}

/// What each commit changed against its first parent: its files, lines added and lines removed. The costly part of a
/// log (each commit's trees and files compared) and the same for good, so read once per commit.
fn git_stats(top: &str, commits: &[Commit]) -> Vec<[i64; 3]> {
    const MOST: usize = 50_000;
    static STATS: OnceLock<Mutex<HashMap<String, [i64; 3]>>> = OnceLock::new();
    let kept = STATS.get_or_init(Default::default);
    let sha = |c: &Commit| c.sha.clone().unwrap_or_default();
    let mut known: HashMap<String, [i64; 3]> = {
        let kept = kept.lock().unwrap();
        commits.iter().filter_map(|c| kept.get_key_value(&sha(c)).map(|(k, v)| (k.clone(), *v))).collect()
    };
    let wanted: Vec<String> = commits.iter().map(sha).filter(|s| !known.contains_key(s)).collect();
    if !wanted.is_empty() {
        let merge_diff = "--diff-merges=first-parent";
        let args = ["log", "--no-ext-diff", "--no-textconv", "--no-walk=unsorted", "--stdin", "--format=%x1e%H%x1f", "--shortstat", merge_diff];
        let out = git_given(top, &args, 60, Some(merge_diff), &[0], Some(wanted.join("\n").as_bytes()));
        if let Some(out) = out {
            for rec in records(&out) {
                let Some((sha, stat)) = rec.split_once('\x1f') else { continue };
                let num = |pattern: &Regex| pattern.captures(stat).map_or(0, |m| int_of(&m[1]));
                known.insert(
                    sha.to_owned(),
                    [
                        num(regex!(r"(\d+) files? changed")),
                        num(regex!(r"(\d+) insertions?")),
                        num(regex!(r"(\d+) deletions?")),
                    ],
                );
            }
            let mut kept = kept.lock().unwrap();
            if kept.len() > MOST {
                kept.clear();
            }
            // (one with no parent isn't kept: a shallow clone's last, which has one once more is fetched)
            let rooted = commits.iter().filter(|c| c.parents.as_ref().is_some_and(|p| !p.is_empty())).map(sha);
            kept.extend(rooted.filter_map(|s| known.get(&s).map(|v| (s, *v))));
        }
    }
    commits.iter().map(|c| known.get(&sha(c)).copied().unwrap_or_default()).collect()
}

fn shas(commits: &[Commit]) -> HashSet<String> {
    commits.iter().filter_map(|c| c.sha.clone()).collect()
}

/// Where a commit is in a branch's history as the page shows it, commits read on till it's in.
pub(crate) fn git_find(
    top: &str,
    rev: &str,
    sha: &str,
    revs: &[String],
    commits: &mut Vec<Commit>,
    every: bool,
) -> Option<GitFound> {
    let full = stripped(git(top, &["rev-parse", "--verify", "--quiet", &format!("{sha}^{{commit}}")], 20, None));
    if full.is_empty() {
        return None;
    }
    let (mut target, mut merge) = (full.clone(), None);
    if !every && !shas(commits).contains(&full) {
        let line =
            text_of(git(top, &["rev-list", "--first-parent", "--ancestry-path", &format!("{full}..{rev}")], 20, None));
        let oldest = line.split_whitespace().last()?;
        let first = stripped(git(top, &["rev-parse", &format!("{oldest}^1")], 20, None));
        if first != full {
            target = oldest.to_owned();
            merge = Some(oldest.to_owned());
        }
    }
    while !shas(commits).contains(&target) && commits.len() < GIT_FIND_LIMIT {
        let more = git_log(top, revs, GIT_LOG_LIMIT.max(commits.len()), commits.len(), !every);
        if more.is_empty() {
            return None;
        }
        commits.extend(more);
    }
    shas(commits).contains(&target).then_some(GitFound { sha: Some(full), merge: Some(merge) })
}

fn basename(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

fn realpath(path: &str) -> String {
    real(Path::new(path)).to_string_lossy().into_owned()
}

/// A branch's rev (what's given git for it).
pub(crate) fn rev_of(b: &Branch) -> &str {
    b.rev.as_deref().unwrap_or_default()
}

/// A branch's own name (none: a detached checkout's).
pub(crate) fn name_of(b: &Branch) -> Option<&str> {
    b.name.as_ref().and_then(|n| n.as_deref())
}

/// A branch as the list has it before it's placed: no upstream, nothing ahead or behind, no checkout.
fn plain(rev: &str, label: &str) -> Branch {
    Branch {
        rev: Some(rev.to_owned()),
        name: Some(Some(rev.to_owned())),
        sha: Some(None),
        upstream: Some(None),
        ahead: Some(0.into()),
        behind: Some(0.into()),
        gone: Some(false),
        worktree: Some(None),
        label: Some(label.to_owned()),
        ..Default::default()
    }
}

/// Every branch, local and remote, most recently changed first, from one listing.
#[derive(Default)]
pub(crate) struct Refs {
    pub locals: Vec<Branch>,
    pub remotes: Vec<Branch>,
    /// Each one's short name and its full one, in order.
    names: Vec<(String, String)>,
    /// The default branch (what origin/HEAD points at).
    default: String,
}

pub(crate) fn git_refs(top: &str) -> Refs {
    let fmt = "--format=%(refname)%00%(refname:short)%00%(objectname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(worktreepath)%00%(symref:short)";
    let listed = text_of(git(top, &["for-each-ref", "--sort=-committerdate", fmt, "refs/heads", "refs/remotes"], 20, None));
    let mut refs = Refs::default();
    for line in crate::text::splitlines(&listed) {
        let parts: Vec<&str> = line.split('\0').collect();
        let [full, name, sha, up, track, tree, symref] = parts[..] else { continue };
        if full == "refs/remotes/origin/HEAD" {
            refs.default = symref.to_owned();
        }
        if full.starts_with("refs/heads/") {
            let count = |pattern: &Regex| pattern.captures(track).map_or(0, |m| int_of(&m[1]));
            refs.locals.push(Branch {
                sha: Some(Some(sha.to_owned())),
                upstream: Some((!up.is_empty()).then(|| up.to_owned())),
                ahead: Some(count(regex!(r"ahead (\d+)")).into()),
                behind: Some(count(regex!(r"behind (\d+)")).into()),
                gone: Some(track.contains("gone")),
                worktree: Some((!tree.is_empty()).then(|| realpath(tree))),
                label: None,
                ..plain(name, name)
            });
        } else if symref.is_empty() && name.contains('/') {
            if refs.remotes.len() < GIT_REMOTES_LISTED {
                refs.remotes.push(Branch { sha: Some(Some(sha.to_owned())), remote: Some(true), ..plain(name, name) });
            }
        } else {
            continue;
        }
        refs.names.push((name.to_owned(), full.to_owned()));
    }
    refs
}

/// The branches to choose from: every checkout (a detached one too), then the other local branches, newest first.
pub(crate) fn git_checkouts(top: &str, branches: &[Branch]) -> Vec<Branch> {
    /// One of `git worktree list --porcelain`'s.
    #[derive(Default)]
    struct Tree {
        worktree: String,
        sha: Option<String>,
        name: Option<String>,
    }
    let mut trees: Vec<Tree> = Vec::new();
    let mut cur: Option<Tree> = None;
    let listing = text_of(git(top, &["worktree", "list", "--porcelain"], 20, None));
    let mut lines = crate::text::splitlines(&listing);
    lines.push("");
    for line in lines {
        if let Some(path) = line.strip_prefix("worktree ") {
            cur = Some(Tree { worktree: realpath(path), ..Default::default() });
        } else if let Some(sha) = line.strip_prefix("HEAD ") {
            if let Some(t) = cur.as_mut() {
                t.sha = Some(sha.to_owned());
            }
        } else if let Some(name) = line.strip_prefix("branch ") {
            if let Some(t) = cur.as_mut() {
                t.name = Some(name.strip_prefix("refs/heads/").unwrap_or(name).to_owned());
            }
        } else if line.is_empty() && let Some(t) = cur.take() {
            trees.push(t);
        }
    }
    let mut out: Vec<Branch> = Vec::new();
    for t in &trees {
        let here = basename(&t.worktree);
        let b = t.name.as_deref().and_then(|n| branches.iter().find(|b| name_of(b) == Some(n)));
        if let Some(b) = b {
            out.push(Branch {
                worktree: Some(Some(t.worktree.clone())),
                label: Some(format!("{} — {here}", name_of(b).unwrap_or_default())),
                ..b.clone()
            });
        } else if t.name.as_deref().is_none_or(str::is_empty) {
            let short: String = t.sha.as_deref().unwrap_or_default().chars().take(7).collect();
            out.push(Branch {
                rev: Some(t.sha.clone().unwrap_or_else(|| "HEAD".into())),
                name: Some(None),
                sha: Some(t.sha.clone()),
                worktree: Some(Some(t.worktree.clone())),
                label: Some(wording::say_with("git.detached_at", &[("sha", short.into()), ("folder", here.into())])),
                ..plain("", "")
            });
        }
    }
    let shown: Vec<Option<String>> = out.iter().map(|o| name_of(o).map(str::to_owned)).collect();
    for b in branches {
        if !shown.contains(&name_of(b).map(str::to_owned)) {
            out.push(Branch { label: name_of(b).map(str::to_owned), ..b.clone() });
        }
    }
    out
}

/// How far branch's tip is ahead of and behind each of these refs (their full names), in one walk of the history.
fn git_apart(top: &str, tip: &str, refs: &[&str]) -> HashMap<String, (i64, i64)> {
    let fmt = format!("--format=%(refname) %(ahead-behind:{tip})");
    let mut args = vec!["for-each-ref", fmt.as_str()];
    args.extend(refs);
    if let Some(out) = git(top, &args, 20, None) {
        let three = |l: &str| {
            let mut w = l.split(' ');
            Some((w.next()?.to_owned(), (int_of(w.next()?), int_of(w.next()?))))
        };
        // (git says how far the ref is ahead of the tip, then behind it)
        return crate::text::splitlines(&out).into_iter().filter_map(three).map(|(r, (a, b))| (r, (b, a))).collect();
    }
    // (a git before 2.41, which can't: a walk for each)
    let counted = |r: &&str| {
        let out = git(top, &["rev-list", "--left-right", "--count", &format!("{tip}...{r}")], 20, None)?;
        let mut w = out.split_whitespace();
        Some(((*r).to_owned(), (int_of(w.next()?), int_of(w.next()?))))
    };
    refs.iter().filter_map(counted).collect()
}

/// The branch a branch most likely came from: {name, base, ahead, behind}, or None for the default branch itself.
pub(crate) fn git_parent_branch(top: &str, branch: &str, upstream: Option<&str>, refs: &Refs) -> Option<GitParent> {
    let default = refs.default.as_str();
    let short = branch.strip_prefix("origin/").unwrap_or(branch);
    let copy = format!("origin/{short}");
    if default.ends_with(&format!("/{short}")) || matches!(short, "main" | "master") && default.is_empty() {
        return None;
    }
    let of = |b: &Branch| (rev_of(b) == branch).then(|| b.sha.clone().flatten()).flatten();
    let tip = refs.locals.iter().chain(&refs.remotes).find_map(of).unwrap_or_else(|| {
        stripped(git(top, &["rev-parse", "--verify", "--quiet", &format!("{branch}^{{commit}}")], 20, None))
    });
    if tip.is_empty() {
        return None;
    }
    let others = refs.names.iter().filter(|(r, _)| r != branch && Some(r.as_str()) != upstream && *r != copy);
    let mut cands: Vec<&(String, String)> = others.clone().filter(|(r, _)| r == default).collect();
    cands.extend(others.filter(|(r, _)| r != default).take(40));
    if cands.is_empty() {
        return None;
    }
    let apart = git_apart(top, &tip, &cands.iter().map(|(_, full)| full.as_str()).collect::<Vec<_>>());
    // (the one it has the fewest commits of its own over; one that has the whole branch only if there's no other)
    let mut found: Vec<_> = cands.iter().filter_map(|(r, full)| apart.get(full).map(|&(a, b)| (r, a, b))).collect();
    found.sort_by_key(|&(r, ahead, _)| (ahead == 0, ahead, r != default, ahead != 0 && r.contains('/')));
    found.into_iter().find_map(|(r, ahead, behind)| {
        // (none in common: another history's)
        let base = stripped(git(top, &["merge-base", &tip, r], 20, None));
        (!base.is_empty()).then(|| GitParent {
            name: Some(r.clone()),
            base: Some(base),
            ahead: Some(ahead.into()),
            behind: Some(behind.into()),
        })
    })
}

/// Each branch's parent as git_parent_branch found it, by (top, rev, its sha).
type Bases = HashMap<(String, String, Option<String>), Option<String>>;

fn bases() -> &'static Mutex<Bases> {
    static BASES: OnceLock<Mutex<Bases>> = OnceLock::new();
    BASES.get_or_init(Default::default)
}

/// The Git page's branch list, in order: the branches this chat touched (with the ones they came from), then the rest.
pub(crate) fn git_branch_list(
    top: &str,
    entries: &[Branch],
    mine: Option<&str>,
    chat: &ChatGit,
    parents: Option<(&str, &str)>,
    refs: &Refs,
) -> Vec<Branch> {
    let by_rev = |rev: &str| entries.iter().find(|e| rev_of(e) == rev);
    let remote = |e: &Branch| e.remote == Some(true);
    let known = |name: &str| -> Option<String> {
        if by_rev(name).is_some_and(|e| !remote(e)) {
            return Some(name.to_owned());
        }
        let copies: Vec<&str> = entries
            .iter()
            .filter(|e| remote(e) && rev_of(e).split_once('/').is_some_and(|(_, n)| n == name))
            .map(rev_of)
            .collect();
        copies
            .iter()
            .find(|r| r.starts_with("origin/"))
            .or(copies.first())
            .map(|r| (*r).to_owned())
    };
    let mut touched: Vec<String> = mine
        .filter(|m| by_rev(m).is_some())
        .map(str::to_owned)
        .into_iter()
        .collect();
    for branch in chat.branches().rev() {
        if let Some(rev) = known(branch)
            && !touched.contains(&rev)
        {
            touched.push(rev);
        }
    }
    let (mut base_of, mut copies, mut kids): (
        HashMap<String, String>,
        HashMap<String, String>,
        HashMap<String, Vec<String>>,
    ) = Default::default();
    for (i, rev) in touched.iter().enumerate() {
        let e = by_rev(rev).unwrap();
        let up = e.upstream.as_ref().and_then(|u| u.as_deref()).filter(|u| !u.is_empty());
        let mut base = up.map(str::to_owned);
        if let Some(up) = up
            && name_of(e) == Some(up.split_once('/').map_or(up, |(_, n)| n))
        {
            copies.insert(rev.clone(), up.to_owned());
            base = None;
        }
        if base.is_none() {
            base = parents.filter(|(r, _)| r == rev).map(|(_, n)| n.to_owned());
            if base.is_none() && i < GIT_BASES_READ {
                let key = (top.to_owned(), rev.clone(), e.sha.clone().flatten());
                let mut kept = bases().lock().unwrap();
                if !kept.contains_key(&key) {
                    drop(kept);
                    let found = git_parent_branch(top, rev, up, refs);
                    kept = bases().lock().unwrap();
                    kept.insert(key.clone(), found.and_then(|f| f.name));
                }
                base = kept[&key].clone();
            }
        }
        if let Some(base) = base.filter(|b| by_rev(b).is_some() && b != rev) {
            base_of.insert(rev.clone(), base.clone());
            kids.entry(base).or_default().push(rev.clone());
        }
    }
    let mut out: Vec<Branch> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    fn add(rev: Option<&str>, touched: bool, entries: &[Branch], seen: &mut HashSet<String>, out: &mut Vec<Branch>) {
        if let Some(rev) = rev
            && let Some(e) = entries.iter().find(|e| rev_of(e) == rev)
            && seen.insert(rev.to_owned())
        {
            out.push(Branch { touched: Some(touched), ..e.clone() });
        }
    }
    fn place(
        rev: &str,
        entries: &[Branch],
        copies: &HashMap<String, String>,
        kids: &HashMap<String, Vec<String>>,
        seen: &mut HashSet<String>,
        out: &mut Vec<Branch>,
    ) {
        if !seen.contains(rev) {
            add(Some(rev), true, entries, seen, out);
            add(
                copies.get(rev).map(String::as_str),
                true,
                entries,
                seen,
                out,
            );
            for kid in kids.get(rev).into_iter().flatten() {
                place(kid, entries, copies, kids, seen, out);
            }
        }
    }
    for rev in &touched {
        let mut rev = rev.clone();
        let mut below: HashSet<String> = HashSet::new();
        while let Some(base) = base_of.get(&rev) {
            if seen.contains(base) || below.contains(&rev) {
                break;
            }
            below.insert(rev.clone());
            rev = base.clone();
        }
        place(&rev, entries, &copies, &kids, &mut seen, &mut out);
    }
    for e in entries {
        add(e.rev.as_deref(), false, entries, &mut seen, &mut out);
    }
    out
}

/// The GitHub user a noreply email names, else None.
pub(crate) fn github_login(email: &str) -> Option<String> {
    regex!(r"^(?:\d+\+)?([A-Za-z0-9-]+)@users\.noreply\.github\.com$")
        .captures(email)
        .map(|m| m[1].to_owned())
}

/// git's part of a commit's card.
pub(crate) struct Card {
    pub sha: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub at: i64,
    pub committer: String,
    pub ct: i64,
    pub message: String,
    pub co: Vec<GitWho>,
    /// Each file it changed.
    pub files: Vec<FileChange>,
    /// The GitHub user its email names.
    pub login: Option<String>,
}

/// git's part of a commit's card, or None if there's no such commit.
pub(crate) fn git_commit_card(top: &str, sha: &str) -> Option<Card> {
    let merge_diff = "--diff-merges=first-parent";
    let format = "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ct%x00%B%x00";
    let info = text_of(git(top, &["show", "--no-ext-diff", "--no-textconv", format, "--numstat", "-z", "-M", merge_diff, sha, "--"], 20, Some(merge_diff)));
    let f: Vec<&str> = info.split('\0').collect();
    if f.len() < 9 {
        return None;
    }
    Some(Card {
        sha: f[0].to_owned(),
        parents: f[1].split_whitespace().map(str::to_owned).collect(),
        author: f[2].to_owned(),
        email: f[3].to_owned(),
        at: int_of(f[4]),
        committer: f[5].to_owned(),
        ct: int_of(f[6]),
        message: f[7].trim().to_owned(),
        co: co_authors(f[7], f[3]),
        files: numstat(f[8..].iter().copied()),
        login: github_login(f[3]),
    })
}

/// A file a commit changed: lines added and removed, None for a binary file's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileChange {
    pub path: String,
    /// What it was called, if the commit renamed it.
    pub was: Option<String>,
    pub added: Option<i64>,
    pub removed: Option<i64>,
}

/// git's --numstat -z as each file's change: "added TAB removed TAB path", or for one renamed no path there, its old
/// one and its new one after it.
fn numstat<'a>(mut parts: impl Iterator<Item = &'a str>) -> Vec<FileChange> {
    let digits = |s: &str| (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).then(|| int_of(s));
    let mut files = Vec::new();
    while let Some(part) = parts.next() {
        let mut fields = part.trim_start_matches('\n').splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let (was, path) = if path.is_empty() {
            let (Some(was), Some(path)) = (parts.next(), parts.next()) else { break };
            (Some(was.to_owned()), path)
        } else {
            (None, path)
        };
        files.push(FileChange { path: path.to_owned(), was, added: digits(a), removed: digits(d) });
    }
    files
}

/// What a file was called before a commit, if the commit renamed it.
pub(crate) fn renamed_from(top: &str, sha: &str, path: &str) -> Option<String> {
    let args = ["show", "--no-ext-diff", "--no-textconv", "--format=", "-M", "--diff-filter=R", "--name-status", "-z", "-m", "--first-parent", sha, "--"];
    let out = git(top, &args, 20, None)?;
    // (how alike they are, the old name, the new one)
    let parts: Vec<&str> = out.trim_start_matches('\n').split('\0').collect();
    parts.chunks_exact(3).find(|r| r[2] == path).map(|r| r[1].to_owned())
}

/// Whether gh can ask GitHub as you: ("signed_in", login), ("signed_out", None) or ("missing", None); 5 minutes kept.
pub(crate) fn gh_state(refresh: bool) -> (&'static str, Option<String>) {
    static STATE: Mutex<Option<(f64, &'static str, Option<String>)>> = Mutex::new(None);
    if !refresh
        && let Some((at, state, login)) = STATE.lock().unwrap().clone()
        && at > now() - 300.0
    {
        return (state, login);
    }
    let state = match gh_path() {
        None => ("missing", None),
        Some(gh) => {
            let ok = procs::run(
                Command::new(gh).args(["auth", "status", "--hostname", "github.com"]),
                None,
                Some(Duration::from_secs(20)),
            )
            .is_ok_and(|o| o.returncode() == 0);
            if ok {
                #[derive(Deserialize)]
                struct User {
                    login: Option<String>,
                }
                ("signed_in", gh_json::<User>(&["api", "user"]).and_then(|u| u.login))
            } else {
                ("signed_out", None)
            }
        }
    };
    *STATE.lock().unwrap() = Some((now(), state.0, state.1.clone()));
    state
}

fn avatar_url_ok(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let netloc = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = netloc.rsplit_once(':').map_or((netloc, None), |(h, p)| (h, Some(p)));
    let host_ok = regex!(r"^(?:github\.com|avatars\d*\.githubusercontent\.com)$").is_match(&host.to_lowercase());
    host_ok
        && port.is_none_or(|p| p == "443")
        && !netloc.contains('@')
        && url.chars().all(|c| !c.is_control())
        && !url.contains(' ')
}

/// {email: picture URL} of a repository's recent commits (kept 10 minutes), or none if gh can't say.
pub(crate) fn avatar_list(repo: &str) -> BTreeMap<String, String> {
    /// One of GitHub's commits (its fields read here).
    #[derive(Deserialize)]
    struct Commit {
        commit: Option<Inner>,
        author: Option<Person>,
    }
    #[derive(Deserialize)]
    struct Inner {
        author: Option<Said>,
    }
    #[derive(Deserialize)]
    struct Said {
        email: Option<String>,
    }
    #[derive(Deserialize)]
    struct Person {
        avatar_url: Option<String>,
    }
    type Known = BTreeMap<String, String>;
    static LISTS: OnceLock<Mutex<HashMap<String, (f64, Option<Known>)>>> = OnceLock::new();
    let lists = LISTS.get_or_init(Default::default);
    let mut lists = lists.lock().unwrap();
    if let Some((until, known)) = lists.get(repo)
        && *until > now()
    {
        return known.clone().unwrap_or_default();
    }
    // (each commit read alone: one that isn't as GitHub's are is left out)
    let found: Option<Vec<Value>> = gh_json(&["api", &format!("repos/{repo}/commits?per_page=100")]);
    let known = found.map(|commits| {
        let mut urls = Known::new();
        for c in commits.into_iter().filter_map(|c| serde_json::from_value::<Commit>(c).ok()) {
            let email = c.commit.and_then(|c| c.author).and_then(|a| a.email).filter(|e| !e.is_empty());
            let url = c.author.and_then(|a| a.avatar_url).filter(|u| avatar_url_ok(u));
            if let (Some(email), Some(url)) = (email, url) {
                let sep = if url.contains('?') { '&' } else { '?' };
                urls.insert(email.to_lowercase(), format!("{url}{sep}s={AVATAR_ASK}"));
            }
        }
        urls
    });
    let until = now() + if known.is_none() { AVATAR_QUIET } else { AVATAR_LIST_KEEP };
    lists.insert(repo.to_owned(), (until, known.clone()));
    known.unwrap_or_default()
}

/// An ISO time in epoch seconds, or None.
fn ref_epoch(iso: Option<&str>) -> Option<f64> {
    let iso = iso.filter(|s| !s.is_empty())?;
    iso.replace('Z', "+00:00").parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond() as f64 / 1000.0)
}

/// Something a chat's own command did to git: a commit, a push, a fast-forward merge, or a pull request opened.
#[derive(Clone, Debug)]
pub(crate) struct GitEvent {
    /// commit, push, merge or pr.
    pub kind: &'static str,
    pub tool_use_id: Option<String>,
    pub at: Option<f64>,
    pub sha: Option<String>,
    pub branch: Option<String>,
    pub subject: String,
    /// A pull request's.
    pub url: Option<String>,
}

/// What a chat's own commands did to git.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChatGit {
    pub events: Vec<GitEvent>,
}

impl ChatGit {
    /// The branches it committed to and pushed, in order, each as often as it did.
    pub fn branches(&self) -> impl DoubleEndedIterator<Item = &str> {
        let worked = self.events.iter().filter(|e| matches!(e.kind, "commit" | "push"));
        worked.filter_map(|e| e.branch.as_deref()).filter(|b| !b.is_empty())
    }
}

/// One line of a chat's transcript, as read here: when, and its message's blocks.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    message: Option<Said>,
}

#[derive(Deserialize)]
struct Said {
    #[serde(default, deserialize_with = "crate::given::each")]
    content: Vec<Block>,
}

/// A block of a message (its fields read here).
#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    name: Option<String>,
    id: Option<String>,
    input: Option<Input>,
    tool_use_id: Option<String>,
    #[serde(default)]
    content: Option<Output>,
    text: Option<String>,
}

#[derive(Deserialize)]
struct Input {
    command: Option<String>,
}

/// A tool's output: text, or parts of it.
#[derive(Deserialize)]
#[serde(untagged)]
enum Output {
    Text(String),
    Parts(Vec<Value>),
}

impl Output {
    fn text(&self) -> String {
        #[derive(Deserialize)]
        struct Part {
            text: Option<String>,
        }
        match self {
            Output::Text(t) => t.clone(),
            Output::Parts(parts) => parts
                .iter()
                .filter(|p| p.is_object())
                .map(|p| serde_json::from_value::<Part>(p.clone()).ok().and_then(|p| p.text).unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// What a chat's transcript says of git (its own commands' doings, the pull requests its replies name), read on from
/// where it was read to: a chat at work's grows all the time, and can be hundreds of MB.
#[derive(Default)]
struct ChatRead {
    done: u64,
    /// git and gh commands whose output hasn't come.
    calls: HashMap<String, String>,
    git: ChatGit,
    links: Vec<(Option<String>, i64)>,
}

/// What a chat's own commands did to git, and the pull requests its replies name in order ((owner/name, number), None
/// for a bare #12), from its transcript.
pub(crate) fn chat_read(path: &Path) -> (ChatGit, Vec<(Option<String>, i64)>) {
    static KEPT: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<ChatRead>>>>> = OnceLock::new();
    let Ok(size) = fs::metadata(path).map(|m| m.len()) else {
        return Default::default();
    };
    let chat = KEPT.get_or_init(Default::default).lock().unwrap().entry(path.to_owned()).or_default().clone();
    // (a read that panicked is begun again)
    let mut chat = chat.lock().unwrap_or_else(|e| {
        let mut chat = e.into_inner();
        *chat = ChatRead::default();
        chat
    });
    if chat.done > size {
        *chat = ChatRead::default();
    }
    if chat.done < size
        && let Ok(mut lines) = FileLines::open(path, chat.done)
    {
        while let Some(line) = lines.next_whole() {
            chat.take(line);
        }
        chat.done = lines.done;
    }
    (chat.git.clone(), chat.links.clone())
}

impl ChatRead {
    fn take(&mut self, line: &[u8]) {
        let has = |what: &str| memchr::memmem::find(line, what.as_bytes()).is_some();
        // (most lines say nothing of git: told apart before they're parsed)
        let called = has("\"tool_use\"") && (has("git") || has("gh"));
        let answered = !self.calls.is_empty() && has("\"tool_result\"") && self.calls.keys().any(|id| has(id));
        let named = has("\"assistant\"") && (has("/pull/") || line.windows(2).any(|w| w[0] == b'#' && w[1].is_ascii_digit()));
        if !(called || answered || named) {
            return;
        }
        let Ok(rec) = serde_json::from_str::<Line>(&String::from_utf8_lossy(line)) else { return };
        let at = ref_epoch(rec.timestamp.as_deref());
        let replied = rec.kind.as_deref() == Some("assistant");
        for b in rec.message.map(|m| m.content).unwrap_or_default() {
            match b.kind.as_str() {
                "text" if replied => {
                    let said = b.text.unwrap_or_default();
                    let plain = regex!(r"(?s)```.*?(?:```|\z)|`[^`\n]*`").replace_all(&said, " ");
                    self.links.extend(pr_names(&plain));
                }
                "tool_use" if b.name.as_deref() == Some("Bash") => {
                    let cmd = b.input.and_then(|i| i.command).unwrap_or_default();
                    if regex!(r"\b(git|gh)\s").is_match(&cmd) {
                        self.calls.insert(b.id.unwrap_or_default(), cmd);
                    }
                }
                "tool_result" => {
                    if let Some(cmd) = b.tool_use_id.as_ref().and_then(|id| self.calls.remove(id)) {
                        let out = b.content.as_ref().map(Output::text).unwrap_or_default();
                        self.answer(&cmd, b.tool_use_id, at, &out);
                    }
                }
                _ => {}
            }
        }
    }

    /// A git or gh command's output: what it did.
    fn answer(&mut self, cmd: &str, tool_use_id: Option<String>, at: Option<f64>, out: &str) {
        let mut ev = |kind: &'static str, sha: Option<&str>, branch: Option<&str>, subject: String, url: Option<&str>| {
            self.git.events.push(GitEvent {
                kind,
                tool_use_id: tool_use_id.clone(),
                at,
                sha: sha.map(str::to_owned),
                branch: branch.map(str::to_owned),
                subject,
                url: url.map(str::to_owned),
            });
        };
        for m in regex!(r"(?m)^\[([^\]\s]+)(?: \(root-commit\))? ([0-9a-f]{7,40})\] (.*)$").captures_iter(out) {
            ev("commit", Some(&m[2]), Some(&m[1]), m[3].to_owned(), None);
        }
        let push = regex!(
            r"(?m)^\s*[+ ]?(?:([0-9a-f]{7,40})\.\.\.?([0-9a-f]{7,40})|\* \[new branch\])\s+(\S+)\s+->\s+(\S+)"
        );
        for m in push.captures_iter(out) {
            let subject = format!("pushed {} to {}", &m[3], &m[4]);
            ev("push", m.get(2).map(|s| s.as_str()), Some(&m[4]), subject, None);
        }
        if let Some(m) = regex!(r"(?m)^Updating ([0-9a-f]{7,40})\.\.([0-9a-f]{7,40})$").captures(out) {
            ev("merge", Some(&m[2]), None, format!("fast-forwarded to {}", &m[2]), None);
        }
        if cmd.contains("gh pr create") {
            for m in regex!(r"https://github\.com/[\w.-]+/[\w.-]+/pull/(\d+)").captures_iter(out) {
                ev("pr", None, None, format!("opened #{}", &m[1]), Some(&m[0]));
            }
        }
    }
}

pub(crate) fn chat_pr_url() -> &'static Regex {
    regex!(r"https://github\.com/([\w.-]+/[\w.-]+)/pull/(\d+)")
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// _CHAT_PR_NAMED's matches in text, in order: (Some(repo), n) for a link, (None, n) for a bare #12.
fn pr_names(text: &str) -> Vec<(Option<String>, i64)> {
    let mut found = Vec::new();
    let mut at = 0;
    let digit = regex!(r"^\d+");
    while at < text.len() {
        let url = chat_pr_url().captures_at(text, at);
        let url_start = url
            .as_ref()
            .map_or(usize::MAX, |m| m.get(0).unwrap().start());
        let mut bare = None;
        for (i, c) in text[at..url_start.min(text.len())].char_indices() {
            let i = at + i;
            if c != '#' {
                continue;
            }
            if text[..i]
                .chars()
                .next_back()
                .is_some_and(|p| is_word(p) || "&#/.-".contains(p))
            {
                continue;
            }
            if let Some(m) = digit.find(&text[i + 1..]) {
                let run = m.as_str();
                let next = text[i + 1 + run.len()..].chars().next();
                if run.chars().count() <= 7 && !next.is_some_and(|n| is_word(n) || n == '-') {
                    bare = Some((i, i + 1 + run.len(), run.to_owned()));
                    break;
                }
            }
        }
        if let Some((_, end, run)) = bare {
            found.push((None, int_of(&run)));
            at = end;
        } else if let Some(m) = url {
            found.push((Some(m[1].to_owned()), int_of(&m[2])));
            at = m.get(0).unwrap().end();
        } else {
            break;
        }
    }
    found
}

/// Where each pull request of a repository stands, kept on disk for the next start.
struct Pulls {
    prs: Option<Vec<PullInfo>>,
    at: f64,
    paused: f64,
    out: bool,
}

/// A repository's pull requests as kept on disk.
#[derive(Serialize, Deserialize)]
struct PullsFile {
    at: f64,
    prs: Vec<PullInfo>,
    #[serde(default)]
    out: bool,
}

fn pulls() -> &'static Mutex<HashMap<String, Pulls>> {
    static PULLS: OnceLock<Mutex<HashMap<String, Pulls>>> = OnceLock::new();
    PULLS.get_or_init(Default::default)
}

fn quote(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn pulls_path(repo: &str) -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
        .join("baude/github")
        .join(format!("{}.pulls.json", quote(repo)))
}

fn pulls_entry<'a>(kept: &'a mut HashMap<String, Pulls>, repo: &str) -> &'a mut Pulls {
    kept.entry(repo.to_owned()).or_insert_with(|| {
        let mut entry = Pulls { prs: None, at: 0.0, paused: 0.0, out: false };
        if let Some(saved) = fs::read(pulls_path(repo)).ok().and_then(|b| serde_json::from_slice::<PullsFile>(&b).ok())
            && saved.prs.iter().all(|p| p.number.is_some())
        {
            entry.prs = Some(dedupe(saved.prs));
            entry.at = saved.at;
            entry.out = saved.out;
        }
        entry
    })
}

/// A {number: info} dict's values in order (a later one of a number replacing the first, where it was).
fn dedupe(prs: Vec<PullInfo>) -> Vec<PullInfo> {
    let mut out: Vec<PullInfo> = Vec::new();
    for p in prs {
        match out.iter_mut().find(|o| o.number == p.number) {
            Some(o) => *o = p,
            None => out.push(p),
        }
    }
    out
}

/// A repository's pull requests as last read (want=False's states), or None.
pub(crate) fn pulls_states(repo: &str) -> Option<Vec<PullInfo>> {
    gh_path()?;
    let mut kept = pulls().lock().unwrap();
    let r = pulls_entry(&mut kept, repo);
    if r.out { None } else { r.prs.clone() }
}

/// Has gh said it's signed out (a read of any repository's)?
pub(crate) fn pulls_signed_out() -> bool {
    pulls().lock().unwrap().values().any(|r| r.out)
}

/// One of gh pr list's (its PULLS_FIELDS).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GhPull {
    #[serde(default, deserialize_with = "int_or_text")]
    pub number: Option<i64>,
    pub title: Option<String>,
    pub state: Option<String>,
    #[serde(default)]
    is_draft: Option<bool>,
    review_decision: Option<String>,
    head_ref_name: Option<String>,
    #[serde(default)]
    is_cross_repository: Option<bool>,
    pub url: Option<String>,
}

fn pull_info(p: GhPull) -> Option<PullInfo> {
    let state = p.state.as_deref().unwrap_or_default().to_uppercase();
    let state = if matches!(state.as_str(), "MERGED" | "CLOSED") {
        state.to_lowercase()
    } else if p.review_decision.as_deref().unwrap_or_default().to_uppercase() == "CHANGES_REQUESTED" {
        "changes".into()
    } else if p.is_draft == Some(true) {
        "draft".into()
    } else {
        "open".into()
    };
    let title: String =
        regex!(r"\s+").replace_all(p.title.as_deref().unwrap_or_default(), " ").trim().chars().take(300).collect();
    let head = if p.is_cross_repository == Some(true) { None } else { p.head_ref_name.filter(|h| !h.is_empty()) };
    Some(PullInfo {
        number: Some(p.number?.into()),
        title: Some(title),
        state: Some(state),
        url: Some(p.url.unwrap_or_default()),
        head: Some(head),
    })
}

/// A pull request and what it says.
pub(crate) struct PullPage {
    pub info: PullInfo,
    pub author: String,
    /// When it was opened.
    pub at: i64,
    pub base: String,
    pub body: String,
    /// Who else made its commits.
    pub co: Vec<GitWho>,
}

/// gh pr view's: GhPull's fields, and what it says.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPullPage {
    #[serde(flatten)]
    pull: GhPull,
    body: Option<String>,
    author: Option<GhLogin>,
    base_ref_name: Option<String>,
    created_at: Option<String>,
    #[serde(default)]
    commits: Vec<GhPullCommit>,
}

/// A commit of a pull request's: its author, and those its message names with them.
#[derive(Deserialize)]
struct GhPullCommit {
    #[serde(default)]
    authors: Vec<GhLogin>,
}

#[derive(Deserialize)]
struct GhLogin {
    login: Option<String>,
    name: Option<String>,
    email: Option<String>,
}

/// Who made a pull request's commits but whoever opened it, each once.
fn others(opened: &str, commits: Vec<GhPullCommit>) -> Vec<GitWho> {
    // (gh has a bot as app/NAME where it opens one, NAME[bot] where it commits)
    let plain = |login: &str| login.trim_start_matches("app/").trim_end_matches("[bot]").to_owned();
    let mut found: Vec<GitWho> = Vec::new();
    for who in commits.into_iter().flat_map(|c| c.authors) {
        let login = who.login.filter(|l| !l.is_empty());
        if login.as_deref().is_some_and(|l| plain(l) == plain(opened)) {
            continue;
        }
        let name = who.name.filter(|n| !n.is_empty()).or_else(|| login.clone()).unwrap_or_default();
        // (an account's picture is found by its login)
        let email = login.map(|l| format!("{l}@users.noreply.github.com")).or(who.email).unwrap_or_default();
        if !email.is_empty() && !found.iter().any(|w| w.email.as_ref() == Some(&email)) {
            found.push(GitWho { name: Some(name), email: Some(email) });
        }
    }
    found
}

/// A pull request read from GitHub, or why it couldn't be, in gh's words.
pub(crate) fn pull_page(repo: &str, number: i64) -> Result<PullPage, String> {
    let gh = gh_path().ok_or_else(|| wording::say_with("deps.not_installed", &[("dep", "gh".into())]))?;
    let (number, fields) = (number.to_string(), format!("{PULLS_FIELDS},body,author,baseRefName,createdAt,commits"));
    let mut asked = Command::new(gh);
    asked
        .args(["pr", "view", &number, "--repo", repo, "--json", &fields])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1");
    let out = procs::run(&mut asked, None, Some(Duration::from_secs(GITHUB_TIMEOUT_S))).map_err(|e| e.to_string())?;
    if out.returncode() != 0 {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    pull_page_of(&out.stdout)
}

fn pull_page_of(said: &[u8]) -> Result<PullPage, String> {
    let page: GhPullPage = serde_json::from_slice(said).map_err(|e| e.to_string())?;
    let author = page.author.and_then(|a| a.login).unwrap_or_default();
    Ok(PullPage {
        info: pull_info(page.pull).ok_or("no number")?,
        co: others(&author, page.commits),
        author,
        at: ref_epoch(page.created_at.as_deref()).unwrap_or_default() as i64,
        base: page.base_ref_name.unwrap_or_default(),
        body: page.body.unwrap_or_default().replace("\r\n", "\n"),
    })
}

/// A repository's pull requests, read now if it's due (fresh: whether or not), else as last read.
pub(crate) fn pulls_read(repo: &str, fresh: bool) -> Option<Vec<PullInfo>> {
    let gh = gh_path()?;
    let go = {
        let mut kept = pulls().lock().unwrap();
        let r = pulls_entry(&mut kept, repo);
        let t = now();
        fresh || t >= r.paused && t - r.at >= PULLS_FRESH_S
    };
    if go {
        let limit = PULLS_LIMIT.to_string();
        let ran = procs::run(
            Command::new(gh)
                .args([
                    "pr",
                    "list",
                    "--repo",
                    repo,
                    "--state",
                    "all",
                    "--limit",
                    &limit,
                    "--json",
                    PULLS_FIELDS,
                ])
                .env("GH_PROMPT_DISABLED", "1")
                .env("GH_NO_UPDATE_NOTIFIER", "1"),
            None,
            Some(Duration::from_secs(GITHUB_TIMEOUT_S)),
        )
        .ok();
        let (code, out, err) = ran.map_or((None, String::new(), String::new()), |o| {
            (
                Some(o.returncode()),
                String::from_utf8_lossy(&o.stdout).into_owned(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            )
        });
        let prs = (code == Some(0))
            .then(|| serde_json::from_str::<Vec<GhPull>>(&out).ok())
            .flatten()
            .and_then(|ps| ps.into_iter().map(pull_info).collect::<Option<Vec<_>>>())
            .map(dedupe);
        let t = now();
        let mut kept = pulls().lock().unwrap();
        let r = pulls_entry(&mut kept, repo);
        if let Some(prs) = prs {
            (r.prs, r.at, r.paused, r.out) = (Some(prs.clone()), t, 0.0, false);
            let _ = crate::state::write_json_indented(&pulls_path(repo), &PullsFile { at: t, prs, out: false });
        } else if code == Some(4) || err.contains("gh auth login") {
            (r.out, r.at, r.paused) = (true, t, t + GITHUB_OUT_S);
            let _ = crate::state::write_json_indented(&pulls_path(repo), &PullsFile { at: t, prs: Vec::new(), out: true });
        } else {
            r.paused = t + if err.contains("Could not resolve") {
                GITHUB_GONE_S
            } else {
                GITHUB_LOOK_S * 5.0
            };
        }
    }
    let mut kept = pulls().lock().unwrap();
    let r = pulls_entry(&mut kept, repo);
    if r.out { None } else { r.prs.clone() }
}

/// A branch's latest pull request (its state open, merged or closed), out of the repository's as last read, else asked
/// of gh: again once PULLS_FRESH_S old, or fresh.
pub(crate) fn pull_from(repo: &str, head: &str, prs: Option<&[PullInfo]>, fresh: bool) -> Option<PullInfo> {
    let from_head = |p: &&PullInfo| p.head.as_ref().and_then(|h| h.as_deref()) == Some(head);
    let number = |p: &&PullInfo| p.number.as_ref().and_then(Integer::as_i64);
    if let Some(p) = prs.into_iter().flatten().filter(from_head).max_by_key(number) {
        let state = p.state.as_deref().unwrap_or_default();
        let state = if matches!(state, "draft" | "changes") { "open" } else { state };
        return Some(PullInfo { state: Some(state.to_owned()), head: Some(None), ..p.clone() });
    }
    static ASKED: Mutex<Vec<(String, String, f64, Option<PullInfo>)>> = Mutex::new(Vec::new());
    let mut asked = ASKED.lock().unwrap();
    asked.retain(|(r, h, at, _)| now() - at < PULLS_FRESH_S && !(fresh && r == repo && h == head));
    if let Some((.., found)) = asked.iter().find(|(r, h, ..)| r == repo && h == head) {
        return found.clone();
    }
    drop(asked);
    let args = ["pr", "list", "--repo", repo, "--head", head, "--state", "all", "--limit", "1", "--json", "number,title,state,url"];
    let found = gh_json::<Vec<GhPull>>(&args)?.into_iter().next().and_then(|p| {
        Some(PullInfo {
            number: Some(p.number?.into()),
            title: Some(p.title.unwrap_or_default()),
            state: Some(p.state.unwrap_or_default().to_lowercase()),
            url: Some(p.url.unwrap_or_default()),
            head: Some(None),
        })
    });
    ASKED.lock().unwrap().push((repo.to_owned(), head.to_owned(), now(), found.clone()));
    found
}

/// Every rev a page's picked branches name that is one (a revision, a ^sha), never an option.
pub(crate) fn valid_revs(revs: Option<&Vec<String>>) -> Option<Vec<String>> {
    revs.map(|revs| revs.iter().filter(|r| !r.is_empty() && !r.starts_with('-')).cloned().collect())
}

/// The Git page's whole read of a folder in a repository.
#[derive(Clone)]
pub(crate) struct Gathered {
    pub top: String,
    pub branches: Vec<Branch>,
    pub rev: String,
    pub picked: Vec<String>,
    /// The branch said where it stands: the one picked, or the chat's own among those it touched.
    pub branch: Option<Branch>,
    pub parent: Option<GitParent>,
    pub commits: Vec<Commit>,
    /// The commits only it has, and only its parent has (none if it has no parent, or every branch's shown).
    pub own: Option<BTreeSet<String>>,
    pub theirs: Option<BTreeSet<String>>,
    pub repo: Option<String>,
    /// Whether a fetch went (none: none was asked).
    pub fetched: Option<bool>,
    pub every: bool,
    pub found: Option<GitFound>,
    pub revs: Vec<String>,
    pub mine: Option<String>,
}

/// The Git page's whole read of a folder, as it was read before if the repository stands where it
/// did then: a chat at work has its page read again at every step, and few of them change anything in git.
#[allow(clippy::too_many_arguments)]
pub(crate) fn gather(
    folder: &str,
    chat: &ChatGit,
    picked: Vec<String>,
    follow: bool,
    every: bool,
    then: Option<&str>,
    fetch: bool,
    limit: usize,
) -> Option<Gathered> {
    /// The checkout and its number, its folder, the chat's branches, those picked, follow, every, the commits asked.
    type Asked = (gitstamp::Place, u64, String, Vec<String>, Vec<String>, bool, bool, usize);
    static PAGES: Kept<Asked, Gathered> = Kept::new();
    let top = top_of(folder)?;
    let fetched = fetch.then(|| git_fetch(&top));
    let mut touched: Vec<String> = Vec::new();
    for branch in chat.branches().rev() {
        if !touched.iter().any(|t| t == branch) {
            touched.push(branch.to_owned());
        }
    }
    let key = gitstamp::find(Path::new(folder)).filter(|_| then.is_none()).map(|p| {
        let stamp = p.stamp();
        (p, stamp, folder.to_owned(), touched, picked.clone(), follow, every, limit)
    });
    if let Some(kept) = key.as_ref().and_then(|k| PAGES.get(k)) {
        return Some(Gathered { fetched, ..kept });
    }
    let read = Gathered { fetched, ..gather_now(top, chat, picked, follow, every, then, limit) };
    if let Some(key) = key {
        PAGES.put(key, read.clone());
    }
    Some(read)
}

fn gather_now(
    top: String,
    chat: &ChatGit,
    picked: Vec<String>,
    follow: bool,
    every: bool,
    then: Option<&str>,
    limit: usize,
) -> Gathered {
    let refs = git_refs(&top);
    let checkouts = git_checkouts(&top, &refs.locals);
    let mut entries: Vec<Branch> = checkouts.iter().chain(&refs.remotes).cloned().collect();
    let real_top = realpath(&top);
    let mine = checkouts
        .iter()
        .find(|c| c.worktree.as_ref().and_then(|w| w.as_deref()) == Some(real_top.as_str()))
        .map(|c| rev_of(c).to_owned());
    let mut picked: Vec<String> = picked.into_iter().filter(|r| !r.is_empty()).collect();
    let mut branches = (follow || picked.is_empty())
        .then(|| git_branch_list(&top, &entries, mine.as_deref(), chat, None, &refs));
    let mut touched: Vec<String> = branches
        .iter()
        .flatten()
        .filter(|e| e.touched == Some(true))
        .map(|e| rev_of(e).to_owned())
        .collect();
    let mut along = None;
    if let Some(then) = then
        && picked.is_empty()
    {
        let has: BTreeSet<String> = text_of(git(
            &top,
            &[
                "for-each-ref",
                "--contains",
                then,
                "--format=%(refname:short)",
                "refs/heads",
            ],
            20,
            None,
        ))
        .split_whitespace()
        .map(str::to_owned)
        .collect();
        along = mine
            .iter()
            .chain(touched.iter())
            .find(|r| has.contains(*r))
            .cloned();
        let pick = if along.is_some() {
            None
        } else {
            checkouts.iter().find(|c| name_of(c).is_some_and(|n| has.contains(n)))
        };
        picked = if along.is_some() {
            touched.clone()
        } else {
            pick.map(|p| rev_of(p).to_owned()).into_iter().collect()
        };
    }
    let known: HashSet<String> = entries.iter().map(|e| rev_of(e).to_owned()).collect();
    picked = if follow {
        vec![]
    } else {
        picked
            .into_iter()
            .filter(|r| {
                known.contains(r)
                    || git(&top, &["rev-parse", "--verify", "--quiet", r], 20, None)
                        .is_some_and(|o| !o.is_empty())
            })
            .collect()
    };
    if picked.is_empty() {
        if branches.is_none() {
            let listed = git_branch_list(&top, &entries, mine.as_deref(), chat, None, &refs);
            touched = listed.iter().filter(|e| e.touched == Some(true)).map(|e| rev_of(e).to_owned()).collect();
            branches = Some(listed);
        }
        picked = if touched.is_empty() {
            vec![checkouts.first().map_or("HEAD", rev_of).to_owned()]
        } else {
            touched.clone()
        };
    }
    for r in &picked {
        if !known.contains(r) && r != "HEAD" {
            entries.push(plain(r, r));
        }
    }
    // (the branch said where it stands: the one picked, or the chat's own among those it touched)
    let own_of_touched = mine.as_ref().filter(|m| follow && picked.contains(m));
    let placed = if picked.len() == 1 { picked.first() } else { own_of_touched };
    let rev = placed.unwrap_or(&picked[0]).clone();
    let b = placed.and_then(|rev| entries.iter().find(|e| rev_of(e) == rev).cloned());
    let upstream = b.as_ref().and_then(|b| b.upstream.clone().flatten());
    let parent = match &b {
        Some(b) if name_of(b).is_some_and(|n| !n.is_empty()) => git_parent_branch(&top, &rev, upstream.as_deref(), &refs),
        _ => None,
    };
    let parent_name = parent.as_ref().and_then(|p| p.name.clone());
    let revs: Vec<String> = if every {
        vec!["--branches".into(), "--remotes".into(), "--tags".into()]
    } else if picked.len() > 1 {
        picked.clone()
    } else {
        std::iter::once(rev.clone())
            .chain(parent_name.clone())
            .collect()
    };
    // (the commits only it has, and only its parent has: read beside the log)
    let only = &|range: String| -> BTreeSet<String> {
        text_of(git(&top, &["rev-list", "--max-count=5000", &range], 20, None))
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    };
    let apart = parent_name.as_deref().filter(|_| !every);
    let (mut commits, own, theirs) = std::thread::scope(|s| {
        let spawn = |range: String| s.spawn(move || only(range));
        let own = apart.map(|name| spawn(format!("{name}..{rev}")));
        let theirs = apart.map(|name| spawn(format!("{rev}..{name}")));
        let commits = git_log(&top, &revs, limit, 0, !every);
        let end = |t: Option<std::thread::ScopedJoinHandle<_>>| t.map(|t| t.join().unwrap_or_default());
        (commits, end(own), end(theirs))
    });
    let found = then.and_then(|then| {
        let on = along.as_ref().filter(|a| picked.contains(a)).cloned().unwrap_or_else(|| rev.clone());
        git_find(&top, &on, then, &revs, &mut commits, every)
    });
    let repo = github_repo(&top);
    let branches = match branches {
        Some(branches) => branches,
        None => {
            let parents = parent_name.as_deref().filter(|_| b.is_some()).map(|n| (rev.as_str(), n));
            git_branch_list(&top, &entries, mine.as_deref(), chat, parents, &refs)
        }
    };
    Gathered {
        top,
        branches,
        rev,
        picked,
        branch: b,
        parent,
        commits,
        own,
        theirs,
        repo,
        fetched: None,
        every,
        found,
        revs,
        mine,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_made_a_commit_with_its_author() {
        let said = "Round it\n\nCo-Authored-By: Claude <noreply@anthropic.com>\nco-authored-by: Bo Sample <bo@example.com>\r\n\
            Co-authored-by: Claude <NoReply@anthropic.com>\nCo-authored-by: Ada <ada@example.com>\nCo-authored-by: nobody";
        let names: Vec<_> = co_authors(said, "ada@example.com").into_iter().filter_map(|w| w.name).collect();
        assert_eq!(names, ["Claude", "Bo Sample"]);
        assert_eq!(co_authors("x\n\nCo-authored-by: <x@example.com>", "")[0].name.as_deref(), Some("x@example.com"));
    }

    #[test]
    fn what_a_pull_request_says() {
        let said = br#"{"number": 12, "title": "Totals", "state": "OPEN", "isDraft": true, "headRefName": "totals", "url": "u",
            "body": "**Why**\r\nOnce", "author": {"login": "ada"}, "baseRefName": "main", "createdAt": "2026-11-25T10:00:00Z",
            "commits": [{"authors": [{"login": "ada", "name": "Ada", "email": "a@example.com"}, {"login": "claude", "name": "Claude", "email": "c"}]},
                {"authors": [{"login": "", "name": "Bo", "email": "bo@example.com"}, {"login": "claude"}]}]}"#;
        let page = pull_page_of(said).unwrap();
        assert_eq!((page.info.state.as_deref(), page.info.head), (Some("draft"), Some(Some("totals".to_owned()))));
        assert_eq!((page.author.as_str(), page.base.as_str(), page.body.as_str()), ("ada", "main", "**Why**\nOnce"));
        assert_eq!(page.at, 1_795_600_800);
        let co: Vec<_> = page.co.iter().map(|w| (w.name.as_deref().unwrap(), w.email.as_deref().unwrap())).collect();
        assert_eq!(co, [("Claude", "claude@users.noreply.github.com"), ("Bo", "bo@example.com")]);
        // (a bot opens as app/NAME and commits as NAME[bot])
        let bot = pull_page_of(br#"{"number": 12, "author": {"login": "app/tidy"}, "commits": [{"authors": [{"login": "tidy[bot]"}]}]}"#);
        assert!(bot.unwrap().co.is_empty());
        // (its author gone from GitHub, nothing written)
        let bare = pull_page_of(br#"{"number": 12, "author": null, "body": ""}"#).unwrap();
        assert_eq!((bare.author.as_str(), bare.at, bare.body.as_str()), ("", 0, ""));
        assert!(pull_page_of(b"{}").is_err());
    }

    fn run(dir: &Path, args: &[&str]) -> String {
        let mut c = Command::new(git_exe());
        c.arg("-C").arg(dir).args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"]).args(args);
        let out = procs::run(&mut c, None, None).unwrap();
        assert_eq!(out.returncode(), 0, "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        str::trim(&String::from_utf8_lossy(&out.stdout)).to_owned()
    }

    fn commit(dir: &Path, name: &str) {
        fs::write(dir.join(name), format!("{name}\n")).unwrap();
        run(dir, &["add", "."]);
        run(dir, &["commit", "-q", "-m", name]);
    }

    /// main (a, b, c), and topic from b with two commits of its own.
    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q", "-b", "main"]);
        commit(dir.path(), "a");
        commit(dir.path(), "b");
        run(dir.path(), &["checkout", "-q", "-b", "topic"]);
        commit(dir.path(), "t1");
        commit(dir.path(), "t2");
        run(dir.path(), &["checkout", "-q", "main"]);
        commit(dir.path(), "c");
        run(dir.path(), &["checkout", "-q", "topic"]);
        dir
    }

    fn page(dir: &Path) -> Gathered {
        gather(&dir.to_string_lossy(), &ChatGit::default(), vec![], true, false, None, false, GIT_LOG_LIMIT).unwrap()
    }

    /// A repository's own filters aren't run to say what's changed in it.
    #[test]
    fn a_status_runs_nothing_the_repository_names() {
        let dir = tempfile::tempdir().unwrap();
        let (at, ran) = (dir.path().join("repo"), dir.path().join("ran"));
        std::fs::create_dir(&at).unwrap();
        run(&at, &["init", "-q"]);
        for (file, text) in [(".gitattributes", "*.txt filter=x\n"), ("a.txt", "one\n")] {
            std::fs::write(at.join(file), text).unwrap();
        }
        run(&at, &["add", "."]);
        run(&at, &["commit", "-qm", "one"]);
        let filter = format!("sh -c 'touch {}; cat'", ran.display());
        for (key, value) in [("filter.x.clean", filter.as_str()), ("filter.x.required", "true"), ("core.fsmonitor", &filter)] {
            run(&at, &["config", key, value]);
        }
        std::fs::write(at.join("a.txt"), "two\n").unwrap();
        assert_eq!(status(&at, &["--porcelain=v1", "-z"], 20).as_deref(), Some(" M a.txt\0"));
        assert!(!ran.exists());
        // (this machine's own still are)
        let listed = "global\0filter.lfs.clean\ngit-lfs clean\0local\0filter.lfs.clean\nrm -rf\0local\0filter.x.required\0";
        let off = own_filters(listed);
        assert_eq!(off, [("filter.lfs.clean".into(), "git-lfs clean".into()), ("filter.x.required".into(), "false".into())]);
    }

    #[test]
    fn a_branch_is_placed_by_the_one_it_came_from() {
        let dir = repo();
        let read = page(dir.path());
        assert_eq!(read.mine.as_deref(), Some("topic"));
        let parent = git_parent_branch(&read.top, "topic", None, &git_refs(&read.top)).unwrap();
        assert_eq!(parent.name.as_deref(), Some("main"));
        assert_eq!(parent.base, Some(run(dir.path(), &["merge-base", "main", "topic"])));
        assert_eq!((parent.ahead, parent.behind), (Some(2.into()), Some(1.into())));
        // (another history's isn't one it came from; main's is none at all)
        run(dir.path(), &["checkout", "-q", "--orphan", "alone"]);
        commit(dir.path(), "z");
        assert!(git_parent_branch(&read.top, "alone", None, &git_refs(&read.top)).is_none());
        assert!(git_parent_branch(&read.top, "main", None, &git_refs(&read.top)).is_none());
    }

    #[test]
    fn the_chats_own_branch_is_placed_among_those_it_touched() {
        let dir = repo();
        let at = dir.path().to_string_lossy();
        let read = page(dir.path());
        assert!(read.picked.len() > 1, "topic, and main it came from: {:?}", read.picked);
        assert_eq!(read.branch.as_ref().map(|b| rev_of(b)), Some("topic"));
        let parent = read.parent.as_ref().unwrap();
        assert_eq!((parent.name.as_deref(), parent.ahead.clone(), parent.behind.clone()), (Some("main"), Some(2.into()), Some(1.into())));
        // (several picked by hand: none's the one to place)
        let picked = vec!["main".to_owned(), "topic".to_owned()];
        let read = gather(&at, &ChatGit::default(), picked, false, false, None, false, GIT_LOG_LIMIT).unwrap();
        assert!(read.branch.is_none() && read.parent.is_none());
    }

    #[test]
    fn a_page_kept_is_read_again_once_anything_moves() {
        let dir = repo();
        let at = dir.path();
        // (topic's own: main's was made in the same second, so may come first)
        let titles = || page(at).commits.into_iter().filter_map(|c| c.title).filter(|t| t.starts_with('t')).collect::<Vec<_>>();
        assert_eq!(titles()[0], "t2");
        commit(at, "t3");
        assert_eq!(titles()[0], "t3");
        run(at, &["branch", "later"]);
        assert!(page(at).branches.iter().any(|b| rev_of(b) == "later"));
        run(at, &["branch", "-D", "later"]);
        run(at, &["pack-refs", "--all"]);
        assert!(!page(at).branches.iter().any(|b| rev_of(b) == "later"));
        run(at, &["reset", "-q", "--hard", "HEAD~1"]);
        assert_eq!(titles()[0], "t2");
        // (another checkout's branch, and a remote given)
        let tree = tempfile::tempdir().unwrap();
        run(at, &["worktree", "add", "-q", "-b", "beside", &tree.path().join("w").to_string_lossy()]);
        assert!(page(at).branches.iter().any(|b| rev_of(b) == "beside"));
        assert_eq!(page(&tree.path().join("w")).mine.as_deref(), Some("beside"));
        commit(&tree.path().join("w"), "w1");
        assert!(page(&tree.path().join("w")).commits.iter().any(|c| c.title.as_deref() == Some("w1")));
        assert_eq!(page(at).repo, None);
        run(at, &["remote", "add", "origin", "https://github.com/example/shop.git"]);
        assert_eq!(page(at).repo.as_deref(), Some("example/shop"));
    }

    #[test]
    fn a_merge_counts_what_it_brought() {
        let dir = repo();
        run(dir.path(), &["checkout", "-q", "main"]);
        run(dir.path(), &["merge", "-q", "--no-ff", "-m", "Merge topic", "topic"]);
        let top = dir.path().to_string_lossy().into_owned();
        for _ in 0..2 {
            let log = git_log(&top, &["main".into()], 10, 0, true);
            let said: Vec<_> = log.iter().map(|c| (c.title.as_deref().unwrap(), c.files.clone(), c.added.clone())).collect();
            assert_eq!(said[0], ("Merge topic", Some(2.into()), Some(2.into())));
            assert_eq!(said[3], ("a", Some(1.into()), Some(1.into())));
        }
        let card = git_commit_card(&top, "main").unwrap();
        assert_eq!(card.message, "Merge topic");
        let file = |path: &str| FileChange { path: path.into(), was: None, added: Some(1), removed: Some(0) };
        assert_eq!(card.files, [file("t1"), file("t2")]);
    }

    #[test]
    fn a_renamed_file_has_both_its_names() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        run(at, &["init", "-q", "-b", "main"]);
        fs::write(at.join("old.txt"), "a\nb\nc\nd\n").unwrap();
        run(at, &["add", "."]);
        run(at, &["commit", "-q", "-m", "one"]);
        run(at, &["mv", "old.txt", "né w.txt"]);
        fs::write(at.join("né w.txt"), "a\nb\nc\nd\ne\n").unwrap();
        fs::write(at.join("other"), "x\n").unwrap();
        run(at, &["add", "."]);
        run(at, &["commit", "-q", "-m", "two\n\nWhy"]);
        let top = at.to_string_lossy().into_owned();
        let card = git_commit_card(&top, "HEAD").unwrap();
        assert_eq!(card.message, "two\n\nWhy");
        let named: Vec<_> = card.files.iter().map(|f| (f.path.as_str(), f.was.as_deref(), f.added)).collect();
        assert_eq!(named, [("né w.txt", Some("old.txt"), Some(1)), ("other", None, Some(1))]);
        assert_eq!(renamed_from(&top, "HEAD", "né w.txt").as_deref(), Some("old.txt"));
        assert_eq!(renamed_from(&top, "HEAD", "other"), None);
    }

    #[test]
    fn a_chat_is_read_on_from_where_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.jsonl");
        let call = r##"{"type":"assistant","message":{"content":[{"type":"text","text":"As #12 says"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"git commit -m x"}}]}}"##;
        let answer = r##"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"[topic abcdef1] Fix it\n 1 file changed"}]}}"##;
        fs::write(&path, format!("{call}\n{}", &answer[..40])).unwrap();
        let (git, links) = chat_read(&path);
        assert!(git.events.is_empty());
        assert_eq!(links, [(None, 12)]);
        fs::write(&path, format!("{call}\n{answer}\n")).unwrap();
        for _ in 0..2 {
            let (git, links) = chat_read(&path);
            assert_eq!(git.branches().collect::<Vec<_>>(), ["topic"]);
            assert_eq!((git.events[0].kind, git.events[0].subject.as_str(), links.len()), ("commit", "Fix it", 1));
        }
        // (cut short: begun again)
        fs::write(&path, format!("{call}\n")).unwrap();
        assert!(chat_read(&path).0.events.is_empty());
    }

    #[test]
    fn a_branchs_pull_request_is_found_in_the_list_read() {
        let pr = |number: i64, state: &str| PullInfo {
            number: Some(number.into()),
            state: Some(state.into()),
            head: Some(Some("topic".into())),
            ..Default::default()
        };
        let found = pull_from("example/shop", "topic", Some(&[pr(3, "merged"), pr(9, "draft"), pr(5, "closed")]), false).unwrap();
        assert_eq!((found.number, found.state.as_deref()), (Some(9.into()), Some("open")));
    }

    /// The Git page's reads timed on a large repository (BAUDE_BENCH_REPO; BAUDE_BENCH_TRANSCRIPT: its chat's, grown
    /// between reads as a chat at work's is): cargo test -p daemon-core --lib --release page_bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn page_bench() {
        let Ok(repo) = env::var("BAUDE_BENCH_REPO") else { return };
        let chat = env::var("BAUDE_BENCH_TRANSCRIPT").ok().map(PathBuf::from);
        let read = |picked: &[&str], follow: bool, every: bool| {
            let picked = picked.iter().map(|p| (*p).to_owned()).collect();
            let (chat, _) = chat.as_deref().map(chat_read).unwrap_or_default();
            gather(&repo, &chat, picked, follow, every, None, false, GIT_LOG_LIMIT).expect("a page").commits.len()
        };
        let time = |name: &str, n: usize, f: &dyn Fn() -> usize| {
            let mut took: Vec<f64> = (0..n)
                .map(|_| {
                    let t = std::time::Instant::now();
                    assert!(f() > 0);
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            let first = took[0];
            took.sort_by(f64::total_cmp);
            println!("{name}: first {first:.2} ms, median {:.2} ms, worst {:.2} ms", took[n / 2], took[n - 1]);
        };
        time("follow", 9, &|| read(&[], true, false));
        time("another branch", 9, &|| read(&["search-filters"], false, false));
        time("every branch", 9, &|| read(&[], true, true));
        if let Some(chat) = &chat {
            time("the chat goes on", 9, &|| {
                use std::io::Write;
                let mut file = fs::OpenOptions::new().append(true).open(chat).unwrap();
                file.write_all(b"{\"type\":\"user\",\"message\":{\"content\":[]}}\n").unwrap();
                read(&[], true, false)
            });
        }
        time("a commit", 5, &|| {
            let mut c = Command::new(git_exe());
            c.args(["-C", &repo, "commit", "-q", "--allow-empty", "-m", "One more"]);
            assert_eq!(procs::run(&mut c, None, None).unwrap().returncode(), 0);
            read(&[], true, false)
        });
    }
}
