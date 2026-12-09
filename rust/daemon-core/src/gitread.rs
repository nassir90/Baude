//! What the Git page reads with git and gh (gitread.py, and lookupgit.py's git runner and pull request states): the
//! log, the branches to choose from and their order, a branch's parent, a commit's card, what a chat's commands did
//! to git, the pull requests its replies name, where each pull request stands (PULLS) and whether gh is signed in.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    env, fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use baude_wire::{
    Integer,
    types::{Branch, Commit, GitFound, GitParent, PullInfo},
};
use regex::Regex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    procs,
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

/// The git to run (lookupgit.git_exe): on PATH, or macOS's developer tools' own rather than /usr/bin/git's stand-in.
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

/// git's output (lookupgit._git), or None if it failed, timed out or git isn't there; legacy_option: tried again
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
    if !Path::new(cwd).is_dir() {
        return None;
    }
    let out = procs::run(
        Command::new(git_exe()).arg("-C").arg(cwd).args(args),
        None,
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
            return git_ok(cwd, &fewer, timeout, None, ok);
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

/// The gh CLI, or None (fixes.gh_path): BAUDE_GH (empty: none), else on PATH or Homebrew's.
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

/// owner/name of the GitHub repository `origin` points at, if it does.
pub(crate) fn github_repo(top: &str) -> Option<String> {
    let url = stripped(git(top, &["remote", "get-url", "origin"], 20, None));
    let m = regex!(r"github\.com[:/]([\w.-]+)/([\w.-]+?)(?:\.git)?/?$").captures(&url)?;
    Some(format!("{}/{}", &m[1], &m[2]))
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

/// Commits reachable from revs, newest first (date order), with what each changed against its first parent.
pub(crate) fn git_log(top: &str, revs: &[String], limit: usize, skip: usize, first_parent: bool) -> Vec<Commit> {
    let (max, skipped, format) =
        (format!("--max-count={limit}"), format!("--skip={skip}"), format!("--format={GIT_FMT}"));
    let mut args: Vec<&str> = vec!["log", "--date-order", &max, &skipped, &format, "--shortstat"];
    if first_parent {
        args.push("--first-parent");
    }
    let merge_diff = "--diff-merges=first-parent";
    args.push(merge_diff);
    args.extend(revs.iter().map(String::as_str));
    args.push("--");
    let out = text_of(git(top, &args, 60, Some(merge_diff)));
    let mut commits = Vec::new();
    for rec in records(&out) {
        let f: Vec<&str> = rec.split('\x1f').collect();
        if f.len() < 10 {
            continue;
        }
        let stat = f[f.len() - 1];
        let num = |pattern: &Regex| Some(Integer::from(pattern.captures(stat).map_or(0, |m| int_of(&m[1]))));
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
            files: num(regex!(r"(\d+) files? changed")),
            added: num(regex!(r"(\d+) insertions?")),
            removed: num(regex!(r"(\d+) deletions?")),
        });
    }
    commits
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

/// The branches to choose from: every checkout (a detached one too), then the other local branches, newest first.
pub(crate) fn git_checkouts(top: &str) -> Vec<Branch> {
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
    let fmt = "--format=%(refname:short)%00%(objectname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(worktreepath)";
    let mut branches: Vec<Branch> = Vec::new();
    for line in
        crate::text::splitlines(&text_of(git(top, &["for-each-ref", "--sort=-committerdate", fmt, "refs/heads"], 20, None)))
    {
        let mut parts: Vec<&str> = line.split('\0').collect();
        parts.resize(parts.len().max(5), "");
        let (name, sha, up, track, tree) = (parts[0], parts[1], parts[2], parts[3], parts[4]);
        let count = |pattern: &Regex| pattern.captures(track).map_or(0, |m| int_of(&m[1]));
        branches.push(Branch {
            sha: Some(Some(sha.to_owned())),
            upstream: Some((!up.is_empty()).then(|| up.to_owned())),
            ahead: Some(count(regex!(r"ahead (\d+)")).into()),
            behind: Some(count(regex!(r"behind (\d+)")).into()),
            gone: Some(track.contains("gone")),
            worktree: Some((!tree.is_empty()).then(|| realpath(tree))),
            label: None,
            ..plain(name, name)
        });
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
        if !shown.contains(&name_of(&b).map(str::to_owned)) {
            out.push(Branch { label: name_of(&b).map(str::to_owned), ..b });
        }
    }
    out
}

/// The branch a branch most likely came from: {name, base, ahead, behind}, or None for the default branch itself.
pub(crate) fn git_parent_branch(top: &str, branch: &str, upstream: Option<&str>) -> Option<GitParent> {
    let tip = stripped(git(
        top,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{branch}^{{commit}}"),
        ],
        20,
        None,
    ));
    if tip.is_empty() {
        return None;
    }
    let default = stripped(git(
        top,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        20,
        None,
    ));
    let short = if branch.starts_with("origin/") {
        branch.split_once('/').unwrap().1
    } else {
        branch
    };
    let is_default = default.ends_with(&format!("/{short}"));
    let skip: Vec<Option<String>> = vec![
        Some(branch.to_owned()),
        upstream.map(str::to_owned),
        Some(format!("origin/{short}")),
        is_default.then(|| default.clone()),
        Some("origin/HEAD".to_owned()),
    ];
    if is_default || matches!(short, "main" | "master") && default.is_empty() {
        return None;
    }
    let listed = text_of(git(
        top,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ],
        20,
        None,
    ));
    let refs: Vec<&str> = crate::text::splitlines(&listed)
        .into_iter()
        .filter(|r| !r.is_empty() && !skip.contains(&Some((*r).to_owned())) && *r != "origin")
        .collect();
    let mut cands: Vec<&str> = if refs.contains(&default.as_str()) {
        vec![default.as_str()]
    } else {
        vec![]
    };
    cands.extend(refs.iter().copied().filter(|r| *r != default).take(40));
    type Key = (i64, bool, bool);
    let (mut best, mut whole): (Option<(Key, String, String)>, Option<(Key, String, String)>) =
        (None, None);
    for r in cands {
        let base = stripped(git(top, &["merge-base", &tip, r], 20, None));
        if base.is_empty() {
            continue;
        }
        let ahead = int_of(&stripped(git(
            top,
            &["rev-list", "--count", &format!("{base}..{tip}")],
            20,
            None,
        )));
        let key = (ahead, r != default, r.contains('/'));
        if base == tip {
            whole = whole.or(Some((key, r.to_owned(), base)));
        } else if best.as_ref().is_none_or(|b| key < b.0) {
            best = Some((key, r.to_owned(), base));
        }
    }
    let best = best.or(whole)?;
    let behind = int_of(&stripped(git(
        top,
        &["rev-list", "--count", &format!("{tip}..{}", best.1)],
        20,
        None,
    )));
    Some(GitParent { name: Some(best.1), base: Some(best.2), ahead: Some(best.0.0.into()), behind: Some(behind.into()) })
}

/// The remote branches, most recently changed first (origin/HEAD left out).
pub(crate) fn git_remote_branches(top: &str) -> Vec<Branch> {
    let listed = text_of(git(
        top,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)%00%(objectname)%00%(symref)",
            "refs/remotes",
        ],
        20,
        None,
    ));
    let mut out = Vec::new();
    for line in crate::text::splitlines(&listed) {
        let mut parts: Vec<&str> = line.split('\0').collect();
        parts.resize(parts.len().max(3), "");
        let (name, sha, symref) = (parts[0], parts[1], parts[2]);
        if !name.is_empty() && symref.is_empty() && name.contains('/') {
            out.push(Branch { sha: Some(Some(sha.to_owned())), remote: Some(true), ..plain(name, name) });
        }
    }
    out.truncate(GIT_REMOTES_LISTED);
    out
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
    for ev in chat.events.iter().rev() {
        if matches!(ev.kind, "commit" | "push")
            && let Some(branch) = ev.branch.as_deref().filter(|b| !b.is_empty())
            && let Some(rev) = known(branch)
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
                    let found = git_parent_branch(top, rev, up);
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
    /// Each file's change: (path, added, removed) (none for a binary file's).
    pub files: Vec<(String, Option<i64>, Option<i64>)>,
    /// The GitHub user its email names.
    pub login: Option<String>,
}

/// git's part of a commit's card, or None if there's no such commit.
pub(crate) fn git_commit_card(top: &str, sha: &str) -> Option<Card> {
    let info = text_of(git(top, &["show", "-s", "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ct%x00%B", sha], 20, None));
    let f: Vec<&str> = info.split('\0').collect();
    if f.len() < 8 {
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
        message: f[7..].join("\0").trim().to_owned(),
        files: git_numstat(top, f[0]),
        login: github_login(f[3]),
    })
}

/// A commit's change per file, against its first parent: [[path, added, removed]], null for a binary file's.
pub(crate) fn git_numstat(top: &str, sha: &str) -> Vec<(String, Option<i64>, Option<i64>)> {
    let out = git(top, &["show", "--numstat", "--format=", "-M", "--diff-merges=first-parent", sha], 20, None)
        .filter(|o| !o.is_empty())
        .or_else(|| git(top, &["show", "--numstat", "--format=", "-M", sha], 20, None))
        .unwrap_or_default();
    let digits = |s: &str| (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).then(|| int_of(s));
    crate::text::splitlines(&out)
        .into_iter()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let (a, d, path) = (parts.next()?, parts.next()?, parts.next()?);
            Some((path.to_owned(), digits(a), digits(d)))
        })
        .collect()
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

/// Python's datetime.fromisoformat(iso.replace("Z", "+00:00")).timestamp(), or None.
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
    #[serde(default, deserialize_with = "blocks")]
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

/// A message's blocks: each that reads as one (text content, a string, has none).
fn blocks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Block>, D::Error> {
    let Value::Array(all) = Value::deserialize(d)? else {
        return Ok(Vec::new());
    };
    Ok(all.into_iter().filter_map(|b| serde_json::from_value(b).ok()).collect())
}

/// What a chat's own commands did to git, from its transcript.
pub(crate) fn chat_git_events(path: &Path) -> ChatGit {
    static KEPT: OnceLock<Mutex<HashMap<PathBuf, (u64, ChatGit)>>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let Ok(size) = fs::metadata(path).map(|m| m.len()) else {
        return ChatGit::default();
    };
    if let Some((at, found)) = kept.lock().unwrap().get(path)
        && *at == size
    {
        return found.clone();
    }
    let (mut calls, mut events): (HashMap<String, String>, Vec<GitEvent>) = Default::default();
    if let Ok(file) = fs::File::open(path) {
        for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if !line.contains("\"tool_use\"") && !line.contains("\"tool_result\"") {
                continue;
            }
            let Ok(rec) = serde_json::from_str::<Line>(&line) else {
                continue;
            };
            let at = ref_epoch(rec.timestamp.as_deref());
            for b in rec.message.map(|m| m.content).unwrap_or_default() {
                if b.kind == "tool_use" && b.name.as_deref() == Some("Bash") {
                    let cmd = b.input.and_then(|i| i.command).unwrap_or_default();
                    if regex!(r"\b(git|gh)\s").is_match(&cmd) {
                        calls.insert(b.id.unwrap_or_default(), cmd);
                    }
                    continue;
                }
                let Some(cmd) = b.tool_use_id.as_ref().and_then(|id| calls.get(id)).filter(|_| b.kind == "tool_result")
                else {
                    continue;
                };
                let out = b.content.as_ref().map(Output::text).unwrap_or_default();
                let mut ev = |kind: &'static str, sha: Option<&str>, branch: Option<&str>, subject: String, url: Option<&str>| {
                    events.push(GitEvent {
                        kind,
                        tool_use_id: b.tool_use_id.clone(),
                        at,
                        sha: sha.map(str::to_owned),
                        branch: branch.map(str::to_owned),
                        subject,
                        url: url.map(str::to_owned),
                    });
                };
                for m in regex!(r"(?m)^\[([^\]\s]+)(?: \(root-commit\))? ([0-9a-f]{7,40})\] (.*)$").captures_iter(&out) {
                    ev("commit", Some(&m[2]), Some(&m[1]), m[3].to_owned(), None);
                }
                let push = regex!(
                    r"(?m)^\s*[+ ]?(?:([0-9a-f]{7,40})\.\.\.?([0-9a-f]{7,40})|\* \[new branch\])\s+(\S+)\s+->\s+(\S+)"
                );
                for m in push.captures_iter(&out) {
                    let subject = format!("pushed {} to {}", &m[3], &m[4]);
                    ev("push", m.get(2).map(|s| s.as_str()), Some(&m[4]), subject, None);
                }
                if let Some(m) = regex!(r"(?m)^Updating ([0-9a-f]{7,40})\.\.([0-9a-f]{7,40})$").captures(&out) {
                    ev("merge", Some(&m[2]), None, format!("fast-forwarded to {}", &m[2]), None);
                }
                if cmd.contains("gh pr create") {
                    for m in regex!(r"https://github\.com/[\w.-]+/[\w.-]+/pull/(\d+)").captures_iter(&out) {
                        ev("pr", None, None, format!("opened #{}", &m[1]), Some(&m[0]));
                    }
                }
            }
        }
    }
    let found = ChatGit { events };
    kept.lock().unwrap().insert(path.to_owned(), (size, found.clone()));
    found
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

/// The pull requests a chat's replies name, in order: [(owner/name, number)], (None, number) for a bare #12.
pub(crate) fn chat_pr_links(path: &Path) -> Vec<(Option<String>, i64)> {
    static KEPT: OnceLock<Mutex<HashMap<PathBuf, (u64, Vec<(Option<String>, i64)>)>>> =
        OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let Ok(size) = fs::metadata(path).map(|m| m.len()) else {
        return vec![];
    };
    let (mut done, mut found) = kept
        .lock()
        .unwrap()
        .get(path)
        .cloned()
        .unwrap_or((0, vec![]));
    if done > size {
        (done, found) = (0, vec![]);
    }
    if done == size {
        return found;
    }
    if let Ok(mut file) = fs::File::open(path)
        && file.seek(SeekFrom::Start(done)).is_ok()
    {
        let mut bytes = Vec::new();
        let _ = file.read_to_end(&mut bytes);
        for raw in bytes.split_inclusive(|b| *b == b'\n') {
            if !raw.ends_with(b"\n") {
                break;
            }
            done += raw.len() as u64;
            let text = String::from_utf8_lossy(raw);
            let has_hash_digit = raw
                .windows(2)
                .any(|w| w[0] == b'#' && w[1].is_ascii_digit());
            if !text.contains("\"assistant\"") || !(text.contains("/pull/") || has_hash_digit) {
                continue;
            }
            let Ok(rec) = serde_json::from_slice::<Line>(raw) else {
                continue;
            };
            if rec.kind.as_deref() != Some("assistant") {
                continue;
            }
            for b in rec.message.map(|m| m.content).unwrap_or_default() {
                if b.kind == "text" {
                    let said = b.text.unwrap_or_default();
                    let plain = regex!(r"(?s)```.*?(?:```|\z)|`[^`\n]*`").replace_all(&said, " ");
                    found.extend(pr_names(&plain));
                }
            }
        }
    }
    kept.lock()
        .unwrap()
        .insert(path.to_owned(), (done, found.clone()));
    found
}

/// Where each pull request of a repository stands (lookupgit.PULLS), kept on disk for the next start.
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

/// Every rev a page's picked branches name that is one (a revision, a ^sha), never an option.
pub(crate) fn valid_revs(revs: Option<&Vec<String>>) -> Option<Vec<String>> {
    revs.map(|revs| revs.iter().filter(|r| !r.is_empty() && !r.starts_with('-')).cloned().collect())
}

/// The Git page's whole read of a folder in a repository.
pub(crate) struct Gathered {
    pub top: String,
    pub branches: Vec<Branch>,
    pub rev: String,
    pub picked: Vec<String>,
    /// The branch picked (one alone).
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
    pub chat: ChatGit,
    pub mine: Option<String>,
}

/// The Git page's whole read of a folder (gitread.gather).
#[allow(clippy::too_many_arguments)]
pub(crate) fn gather(
    folder: &str,
    transcript: Option<&Path>,
    picked: Vec<String>,
    follow: bool,
    every: bool,
    then: Option<&str>,
    gh: bool,
    limit: usize,
) -> Option<Gathered> {
    let top = stripped(git(folder, &["rev-parse", "--show-toplevel"], 20, None));
    if top.is_empty() {
        return None;
    }
    let fetched = gh.then(|| git_fetch(&top));
    let checkouts = git_checkouts(&top);
    let mut entries: Vec<Branch> = checkouts
        .iter()
        .cloned()
        .chain(git_remote_branches(&top))
        .collect();
    let real_top = realpath(&top);
    let mine = checkouts
        .iter()
        .find(|c| c.worktree.as_ref().and_then(|w| w.as_deref()) == Some(real_top.as_str()))
        .map(|c| rev_of(c).to_owned());
    let mut picked: Vec<String> = picked.into_iter().filter(|r| !r.is_empty()).collect();
    let chat = transcript.map(chat_git_events).unwrap_or_default();
    let mut branches = (follow || picked.is_empty())
        .then(|| git_branch_list(&top, &entries, mine.as_deref(), &chat, None));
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
            let listed = git_branch_list(&top, &entries, mine.as_deref(), &chat, None);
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
    let rev = picked[0].clone();
    let b = if picked.len() == 1 {
        entries.iter().find(|e| rev_of(e) == rev).cloned()
    } else {
        None
    };
    let upstream = b.as_ref().and_then(|b| b.upstream.clone().flatten());
    let parent = match &b {
        Some(b) if name_of(b).is_some_and(|n| !n.is_empty()) => git_parent_branch(&top, &rev, upstream.as_deref()),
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
    let mut commits = git_log(&top, &revs, limit, 0, !every);
    let found = match then {
        Some(then) => {
            let on = along
                .as_ref()
                .filter(|a| picked.contains(a))
                .cloned()
                .unwrap_or_else(|| rev.clone());
            git_find(&top, &on, then, &revs, &mut commits, every)
        }
        None => None,
    };
    let (mut own, mut theirs) = (None, None);
    if let Some(name) = parent_name.as_deref()
        && !every
    {
        let set = |range: String| -> Option<BTreeSet<String>> {
            let listed: BTreeSet<String> = text_of(git(
                &top,
                &["rev-list", "--max-count=5000", &range],
                20,
                None,
            ))
            .split_whitespace()
            .map(str::to_owned)
            .collect();
            Some(listed)
        };
        own = set(format!("{name}..{rev}"));
        theirs = set(format!("{rev}..{name}"));
    }
    let repo = github_repo(&top);
    let branches = match branches {
        Some(branches) => branches,
        None => {
            let parents = parent_name.as_deref().filter(|_| b.is_some()).map(|n| (rev.as_str(), n));
            git_branch_list(&top, &entries, mine.as_deref(), &chat, parents)
        }
    };
    Some(Gathered {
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
        fetched,
        every,
        found,
        revs,
        chat,
        mine,
    })
}
