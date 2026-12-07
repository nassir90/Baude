//! What the Git page reads with git and gh (gitread.py, and lookupgit.py's git runner and pull request states): the
//! log, the branches to choose from and their order, a branch's parent, a commit's card, what a chat's commands did
//! to git, the pull requests its replies name, where each pull request stands (PULLS) and whether gh is signed in.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    env, fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    procs,
    state::{now, read_json, real, write_json, xdg},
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

/// A `gh` call's JSON answer, or None if gh is missing, offline or says no.
pub(crate) fn gh_json(args: &[&str]) -> Option<Value> {
    let gh = gh_path()?;
    let out = procs::run(
        Command::new(gh).args(args),
        None,
        Some(Duration::from_secs(20)),
    )
    .ok()?;
    if out.returncode() != 0 {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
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
    procs::run(
        Command::new(git_exe())
            .args(["-C", top, "fetch", "--all", "--quiet"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("GCM_INTERACTIVE", "never")
            .process_group(0),
        None,
        Some(Duration::from_secs(60)),
    )
    .is_ok_and(|o| o.returncode() == 0)
}

use std::os::unix::process::CommandExt;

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

fn refs_of(field: &str) -> Vec<Value> {
    field
        .split(',')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| json!(r))
        .collect()
}

/// Commits reachable from revs, newest first (date order), with what each changed against its first parent.
pub(crate) fn git_log(
    top: &str,
    revs: &[String],
    limit: usize,
    skip: usize,
    first_parent: bool,
) -> Vec<Value> {
    let (max, skipped, format) = (
        format!("--max-count={limit}"),
        format!("--skip={skip}"),
        format!("--format={GIT_FMT}"),
    );
    let mut args: Vec<&str> = vec![
        "log",
        "--date-order",
        &max,
        &skipped,
        &format,
        "--shortstat",
    ];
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
        let num = |pattern: &Regex| pattern.captures(stat).map_or(0, |m| int_of(&m[1]));
        commits.push(json!({"sha": f[0], "parents": f[1].split_whitespace().collect::<Vec<_>>(), "author": f[2],
            "email": f[3], "at": int_of(f[4]), "ct": int_of(f[5]), "refs": refs_of(f[6]), "subject": f[7],
            "title": git_title(f[7], f[8]), "files": num(regex!(r"(\d+) files? changed")),
            "added": num(regex!(r"(\d+) insertions?")), "removed": num(regex!(r"(\d+) deletions?"))}));
    }
    commits
}

fn shas(commits: &[Value]) -> HashSet<String> {
    commits
        .iter()
        .filter_map(|c| c["sha"].as_str().map(str::to_owned))
        .collect()
}

/// Where a commit is in a branch's history as the page shows it ({sha, merge}), commits read on till it's in.
pub(crate) fn git_find(
    top: &str,
    rev: &str,
    sha: &str,
    revs: &[String],
    commits: &mut Vec<Value>,
    every: bool,
) -> Value {
    let full = stripped(git(
        top,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{sha}^{{commit}}"),
        ],
        20,
        None,
    ));
    if full.is_empty() {
        return Value::Null;
    }
    let (mut target, mut merge) = (full.clone(), Value::Null);
    if !every && !shas(commits).contains(&full) {
        let line = text_of(git(
            top,
            &[
                "rev-list",
                "--first-parent",
                "--ancestry-path",
                &format!("{full}..{rev}"),
            ],
            20,
            None,
        ));
        let line: Vec<&str> = line.split_whitespace().collect();
        let Some(oldest) = line.last() else {
            return Value::Null;
        };
        let first = stripped(git(top, &["rev-parse", &format!("{oldest}^1")], 20, None));
        if first != full {
            target = (*oldest).to_owned();
            merge = json!(oldest);
        }
    }
    while !shas(commits).contains(&target) && commits.len() < GIT_FIND_LIMIT {
        let more = git_log(
            top,
            revs,
            GIT_LOG_LIMIT.max(commits.len()),
            commits.len(),
            !every,
        );
        if more.is_empty() {
            return Value::Null;
        }
        commits.extend(more);
    }
    if shas(commits).contains(&target) {
        json!({"sha": full, "merge": merge})
    } else {
        Value::Null
    }
}

fn basename(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

fn realpath(path: &str) -> String {
    real(Path::new(path)).to_string_lossy().into_owned()
}

/// The branches to choose from: every checkout (a detached one too), then the other local branches, newest first.
pub(crate) fn git_checkouts(top: &str) -> Vec<Value> {
    let mut trees: Vec<Map<String, Value>> = Vec::new();
    let mut cur = Map::new();
    let listing = text_of(git(top, &["worktree", "list", "--porcelain"], 20, None));
    let mut lines = crate::text::splitlines(&listing);
    lines.push("");
    for line in lines {
        if let Some(path) = line.strip_prefix("worktree ") {
            cur = Map::new();
            cur.insert("worktree".into(), json!(realpath(path)));
        } else if let Some(sha) = line.strip_prefix("HEAD ") {
            cur.insert("sha".into(), json!(sha));
        } else if let Some(name) = line.strip_prefix("branch ") {
            cur.insert(
                "name".into(),
                json!(name.strip_prefix("refs/heads/").unwrap_or(name)),
            );
        } else if line.is_empty() && !cur.is_empty() {
            trees.push(std::mem::take(&mut cur));
        }
    }
    let fmt = "--format=%(refname:short)%00%(objectname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(worktreepath)";
    let mut branches: Vec<Value> = Vec::new();
    for line in crate::text::splitlines(&text_of(git(
        top,
        &["for-each-ref", "--sort=-committerdate", fmt, "refs/heads"],
        20,
        None,
    ))) {
        let mut parts: Vec<&str> = line.split('\0').collect();
        parts.resize(parts.len().max(5), "");
        let (name, sha, up, track, tree) = (parts[0], parts[1], parts[2], parts[3], parts[4]);
        let ahead = regex!(r"ahead (\d+)")
            .captures(track)
            .map_or(0, |m| int_of(&m[1]));
        let behind = regex!(r"behind (\d+)")
            .captures(track)
            .map_or(0, |m| int_of(&m[1]));
        branches.push(json!({"rev": name, "name": name, "sha": sha, "upstream": if up.is_empty() { Value::Null } else { json!(up) },
            "ahead": ahead, "behind": behind, "gone": track.contains("gone"),
            "worktree": if tree.is_empty() { Value::Null } else { json!(realpath(tree)) }}));
    }
    let mut out: Vec<Value> = Vec::new();
    for t in &trees {
        let worktree = t["worktree"].as_str().unwrap_or_default();
        let here = basename(worktree);
        let b = t
            .get("name")
            .and_then(|n| branches.iter().find(|b| b["name"] == *n));
        if let Some(b) = b {
            let mut entry = b.clone();
            entry["worktree"] = json!(worktree);
            entry["label"] = json!(format!(
                "{} — {here}",
                b["name"].as_str().unwrap_or_default()
            ));
            out.push(entry);
        } else if t
            .get("name")
            .is_none_or(|n| n.as_str().is_none_or(str::is_empty))
        {
            let sha = t.get("sha").and_then(Value::as_str);
            let short: String = sha.unwrap_or_default().chars().take(7).collect();
            out.push(json!({"rev": sha.unwrap_or("HEAD"), "name": null, "sha": sha, "upstream": null, "ahead": 0,
                "behind": 0, "gone": false, "worktree": worktree,
                "label": wording::say("git.detached_at", &[("sha", json!(short)), ("folder", json!(here))])}));
        }
    }
    let shown: Vec<Value> = out.iter().map(|o| o["name"].clone()).collect();
    for b in branches {
        if !shown.contains(&b["name"]) {
            let mut entry = b.clone();
            entry["label"] = b["name"].clone();
            out.push(entry);
        }
    }
    out
}

/// The branch a branch most likely came from: {name, base, ahead, behind}, or None for the default branch itself.
pub(crate) fn git_parent_branch(top: &str, branch: &str, upstream: Option<&str>) -> Value {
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
        return Value::Null;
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
        return Value::Null;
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
    let Some(best) = best.or(whole) else {
        return Value::Null;
    };
    let behind = int_of(&stripped(git(
        top,
        &["rev-list", "--count", &format!("{tip}..{}", best.1)],
        20,
        None,
    )));
    json!({"name": best.1, "base": best.2, "ahead": best.0.0, "behind": behind})
}

/// The remote branches, most recently changed first (origin/HEAD left out).
pub(crate) fn git_remote_branches(top: &str) -> Vec<Value> {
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
            out.push(json!({"rev": name, "name": name, "sha": sha, "upstream": null, "ahead": 0, "behind": 0,
                "gone": false, "worktree": null, "label": name, "remote": true}));
        }
    }
    out.truncate(GIT_REMOTES_LISTED);
    out
}

fn bases() -> &'static Mutex<HashMap<(String, String, Value), Option<String>>> {
    static BASES: OnceLock<Mutex<HashMap<(String, String, Value), Option<String>>>> =
        OnceLock::new();
    BASES.get_or_init(Default::default)
}

/// The Git page's branch list, in order: the branches this chat touched (with the ones they came from), then the rest.
pub(crate) fn git_branch_list(
    top: &str,
    entries: &[Value],
    mine: Option<&str>,
    chat: &Value,
    parents: Option<(&str, &str)>,
) -> Vec<Value> {
    let by_rev = |rev: &str| entries.iter().find(|e| e["rev"] == rev);
    let known = |name: &str| -> Option<String> {
        if by_rev(name).is_some_and(|e| e["remote"] != true) {
            return Some(name.to_owned());
        }
        let copies: Vec<&str> = entries
            .iter()
            .filter(|e| {
                e["remote"] == true
                    && e["rev"]
                        .as_str()
                        .and_then(|r| r.split_once('/'))
                        .is_some_and(|(_, n)| n == name)
            })
            .filter_map(|e| e["rev"].as_str())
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
    for ev in chat["events"].as_array().into_iter().flatten().rev() {
        if matches!(ev["kind"].as_str(), Some("commit" | "push"))
            && let Some(branch) = ev["branch"].as_str().filter(|b| !b.is_empty())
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
        let up = e["upstream"].as_str().filter(|u| !u.is_empty());
        let mut base = up.map(str::to_owned);
        if let Some(up) = up
            && e["name"] == up.split_once('/').map_or(up, |(_, n)| n)
        {
            copies.insert(rev.clone(), up.to_owned());
            base = None;
        }
        if base.is_none() {
            base = parents.filter(|(r, _)| r == rev).map(|(_, n)| n.to_owned());
            if base.is_none() && i < GIT_BASES_READ {
                let key = (top.to_owned(), rev.clone(), e["sha"].clone());
                let mut kept = bases().lock().unwrap();
                if !kept.contains_key(&key) {
                    drop(kept);
                    let found = git_parent_branch(top, rev, up);
                    kept = bases().lock().unwrap();
                    kept.insert(key.clone(), found["name"].as_str().map(str::to_owned));
                }
                base = kept[&key].clone();
            }
        }
        if let Some(base) = base.filter(|b| by_rev(b).is_some() && b != rev) {
            base_of.insert(rev.clone(), base.clone());
            kids.entry(base).or_default().push(rev.clone());
        }
    }
    let mut out: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    fn add(
        rev: Option<&str>,
        touched: bool,
        entries: &[Value],
        seen: &mut HashSet<String>,
        out: &mut Vec<Value>,
    ) {
        if let Some(rev) = rev
            && let Some(e) = entries.iter().find(|e| e["rev"] == rev)
            && seen.insert(rev.to_owned())
        {
            let mut entry = e.clone();
            entry["touched"] = json!(touched);
            out.push(entry);
        }
    }
    fn place(
        rev: &str,
        entries: &[Value],
        copies: &HashMap<String, String>,
        kids: &HashMap<String, Vec<String>>,
        seen: &mut HashSet<String>,
        out: &mut Vec<Value>,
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
        add(e["rev"].as_str(), false, entries, &mut seen, &mut out);
    }
    out
}

/// The GitHub user a noreply email names, else None.
pub(crate) fn github_login(email: &str) -> Option<String> {
    regex!(r"^(?:\d+\+)?([A-Za-z0-9-]+)@users\.noreply\.github\.com$")
        .captures(email)
        .map(|m| m[1].to_owned())
}

/// git's part of a commit's card, or None if there's no such commit.
pub(crate) fn git_commit_card(top: &str, sha: &str) -> Option<Value> {
    let info = text_of(git(
        top,
        &[
            "show",
            "-s",
            "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ct%x00%B",
            sha,
        ],
        20,
        None,
    ));
    let f: Vec<&str> = info.split('\0').collect();
    if f.len() < 8 {
        return None;
    }
    let message = f[7..].join("\0");
    Some(
        json!({"sha": f[0], "parents": f[1].split_whitespace().collect::<Vec<_>>(), "author": f[2], "email": f[3],
        "at": int_of(f[4]), "committer": f[5], "ct": int_of(f[6]), "message": str::trim(&message),
        "files": git_numstat(top, f[0]), "branches": null, "remotes": [], "login": github_login(f[3]), "read": now()}),
    )
}

/// A commit's change per file, against its first parent: [[path, added, removed]], null for a binary file's.
pub(crate) fn git_numstat(top: &str, sha: &str) -> Vec<Value> {
    let out = git(
        top,
        &[
            "show",
            "--numstat",
            "--format=",
            "-M",
            "--diff-merges=first-parent",
            sha,
        ],
        20,
        None,
    )
    .filter(|o| !o.is_empty())
    .or_else(|| {
        git(
            top,
            &["show", "--numstat", "--format=", "-M", sha],
            20,
            None,
        )
    })
    .unwrap_or_default();
    let digits =
        |s: &str| (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).then(|| int_of(s));
    crate::text::splitlines(&out)
        .into_iter()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let (a, d, path) = (parts.next()?, parts.next()?, parts.next()?);
            Some(json!([path, digits(a), digits(d)]))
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
                let user = gh_json(&["api", "user"]);
                (
                    "signed_in",
                    user.and_then(|u| u["login"].as_str().map(str::to_owned)),
                )
            } else {
                ("signed_out", None)
            }
        }
    };
    *STATE.lock().unwrap() = Some((now(), state.0, state.1.clone()));
    state
}

fn avatar_url_ok(url: &Value) -> bool {
    let Some(url) = url.as_str() else {
        return false;
    };
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let netloc = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = netloc
        .rsplit_once(':')
        .map_or((netloc, None), |(h, p)| (h, Some(p)));
    let host_ok = regex!(r"^(?:github\.com|avatars\d*\.githubusercontent\.com)$")
        .is_match(&host.to_lowercase());
    host_ok
        && port.is_none_or(|p| p == "443")
        && !netloc.contains('@')
        && url.chars().all(|c| !c.is_control())
        && !url.contains(' ')
}

/// {email: picture URL} of a repository's recent commits (kept 10 minutes), or {} if gh can't say.
pub(crate) fn avatar_list(repo: &str) -> Value {
    static LISTS: OnceLock<Mutex<HashMap<String, (f64, Option<Value>)>>> = OnceLock::new();
    let lists = LISTS.get_or_init(Default::default);
    let mut lists = lists.lock().unwrap();
    if let Some((until, known)) = lists.get(repo)
        && *until > now()
    {
        return known.clone().unwrap_or(json!({}));
    }
    let found = gh_json(&["api", &format!("repos/{repo}/commits?per_page=100")]);
    let known = found.as_ref().and_then(Value::as_array).map(|commits| {
        let mut urls = Map::new();
        for c in commits {
            let (email, url) = (&c["commit"]["author"]["email"], &c["author"]["avatar_url"]);
            if let Some(email) = email.as_str().filter(|e| !e.is_empty())
                && avatar_url_ok(url)
            {
                let url = url.as_str().unwrap();
                urls.insert(
                    email.to_lowercase(),
                    json!(format!(
                        "{url}{}s={AVATAR_ASK}",
                        if url.contains('?') { '&' } else { '?' }
                    )),
                );
            }
        }
        Value::Object(urls)
    });
    let until = now()
        + if known.is_none() {
            AVATAR_QUIET
        } else {
            AVATAR_LIST_KEEP
        };
    lists.insert(repo.to_owned(), (until, known.clone()));
    known.unwrap_or(json!({}))
}

/// Python's datetime.fromisoformat(iso.replace("Z", "+00:00")).timestamp(), or None.
fn ref_epoch(iso: &Value) -> Value {
    let Some(iso) = iso.as_str().filter(|s| !s.is_empty()) else {
        return Value::Null;
    };
    iso.replace('Z', "+00:00")
        .parse::<jiff::Timestamp>()
        .ok()
        .map_or(Value::Null, |t| {
            serde_json::Value::from(t.as_millisecond() as f64 / 1000.0)
        })
}

/// What a chat's own commands did to git, from its transcript: {commits: {sha: event}, events: [event]}.
pub(crate) fn chat_git_events(path: &Path) -> Value {
    static KEPT: OnceLock<Mutex<HashMap<PathBuf, (u64, Value)>>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let Ok(size) = fs::metadata(path).map(|m| m.len()) else {
        return json!({"commits": {}, "events": []});
    };
    if let Some((at, found)) = kept.lock().unwrap().get(path)
        && *at == size
    {
        return found.clone();
    }
    let (mut calls, mut events): (HashMap<String, String>, Vec<Value>) = Default::default();
    if let Ok(file) = fs::File::open(path) {
        for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if !line.contains("\"tool_use\"") && !line.contains("\"tool_result\"") {
                continue;
            }
            let Ok(rec) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            for b in rec["message"]["content"].as_array().into_iter().flatten() {
                if !b.is_object() {
                    continue;
                }
                if b["type"] == "tool_use" && b["name"] == "Bash" {
                    let cmd = crate::text::str_of(&b["input"]["command"]);
                    let cmd = if b["input"]["command"].is_null() || cmd.is_empty() {
                        String::new()
                    } else {
                        cmd
                    };
                    if regex!(r"\b(git|gh)\s").is_match(&cmd) {
                        calls.insert(id_key(&b["id"]), cmd);
                    }
                } else if b["type"] == "tool_result"
                    && calls.contains_key(&id_key(&b["tool_use_id"]))
                {
                    let out = match &b["content"] {
                        Value::String(s) => s.clone(),
                        Value::Array(parts) => parts
                            .iter()
                            .filter(|x| x.is_object())
                            .map(|x| x["text"].as_str().unwrap_or_default().to_owned())
                            .collect::<Vec<_>>()
                            .join("\n"),
                        _ => String::new(),
                    };
                    let (tid, at) = (b["tool_use_id"].clone(), ref_epoch(&rec["timestamp"]));
                    let mut ev = |kind: &str, fields: Value| {
                        let mut e = json!({"kind": kind, "tool_use_id": tid, "at": at});
                        for (k, v) in fields.as_object().unwrap() {
                            e[k] = v.clone();
                        }
                        events.push(e);
                    };
                    for m in
                        regex!(r"(?m)^\[([^\]\s]+)(?: \(root-commit\))? ([0-9a-f]{7,40})\] (.*)$")
                            .captures_iter(&out)
                    {
                        ev(
                            "commit",
                            json!({"sha": &m[2], "branch": &m[1], "subject": &m[3]}),
                        );
                    }
                    let push = regex!(
                        r"(?m)^\s*[+ ]?(?:([0-9a-f]{7,40})\.\.\.?([0-9a-f]{7,40})|\* \[new branch\])\s+(\S+)\s+->\s+(\S+)"
                    );
                    for m in push.captures_iter(&out) {
                        let sha = m.get(2).map_or(Value::Null, |s| json!(s.as_str()));
                        ev(
                            "push",
                            json!({"sha": sha, "branch": &m[4], "subject": format!("pushed {} to {}", &m[3], &m[4])}),
                        );
                    }
                    if let Some(m) = regex!(r"(?m)^Updating ([0-9a-f]{7,40})\.\.([0-9a-f]{7,40})$")
                        .captures(&out)
                    {
                        ev(
                            "merge",
                            json!({"sha": &m[2], "branch": null, "subject": format!("fast-forwarded to {}", &m[2])}),
                        );
                    }
                    let creates = calls[&id_key(&b["tool_use_id"])].contains("gh pr create");
                    for m in regex!(r"https://github\.com/[\w.-]+/[\w.-]+/pull/(\d+)")
                        .captures_iter(&out)
                    {
                        if creates {
                            ev(
                                "pr",
                                json!({"sha": null, "branch": null, "subject": format!("opened #{}", &m[1]), "url": &m[0]}),
                            );
                        }
                    }
                }
            }
        }
    }
    let mut commits = Map::new();
    for e in events.iter().filter(|e| e["kind"] == "commit") {
        commits.insert(e["sha"].as_str().unwrap_or_default().to_owned(), e.clone());
    }
    let found = json!({"commits": commits, "events": events});
    kept.lock()
        .unwrap()
        .insert(path.to_owned(), (size, found.clone()));
    found
}

fn id_key(id: &Value) -> String {
    id.to_string()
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
            let Ok(rec) = serde_json::from_slice::<Value>(raw) else {
                continue;
            };
            if rec["type"] != "assistant" {
                continue;
            }
            for b in rec["message"]["content"].as_array().into_iter().flatten() {
                if b["type"] == "text" {
                    let said = crate::text::str_of(&b["text"]);
                    let said = if b["text"].is_null() {
                        String::new()
                    } else {
                        said
                    };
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
    prs: Option<Vec<Value>>,
    at: f64,
    paused: f64,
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
        let mut entry = Pulls {
            prs: None,
            at: 0.0,
            paused: 0.0,
            out: false,
        };
        if let Some(saved) = read_json(&pulls_path(repo))
            && let Some(prs) = saved["prs"].as_array()
            && prs.iter().all(|p| p["number"].is_number())
            && let Some(at) = saved["at"].as_f64()
        {
            entry.prs = Some(dedupe(prs.clone()));
            entry.at = at;
            entry.out = py_truthy(&saved["out"]);
        }
        entry
    })
}

fn py_truthy(v: &Value) -> bool {
    crate::state::truthy(v)
}

/// A {number: info} dict's values in order (a later one of a number replacing the first, where it was).
fn dedupe(prs: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for p in prs {
        match out
            .iter_mut()
            .find(|o| o["number"].as_i64() == p["number"].as_i64())
        {
            Some(o) => *o = p,
            None => out.push(p),
        }
    }
    out
}

/// A repository's pull requests as last read (want=False's states), or None.
pub(crate) fn pulls_states(repo: &str) -> Option<Vec<Value>> {
    gh_path()?;
    let mut kept = pulls().lock().unwrap();
    let r = pulls_entry(&mut kept, repo);
    if r.out { None } else { r.prs.clone() }
}

/// Has gh said it's signed out (a read of any repository's)?
pub(crate) fn pulls_signed_out() -> bool {
    pulls().lock().unwrap().values().any(|r| r.out)
}

fn pull_info(p: &Value) -> Option<Value> {
    let state = p["state"].as_str().unwrap_or_default().to_uppercase();
    let state = if matches!(state.as_str(), "MERGED" | "CLOSED") {
        state.to_lowercase()
    } else if p["reviewDecision"]
        .as_str()
        .unwrap_or_default()
        .to_uppercase()
        == "CHANGES_REQUESTED"
    {
        "changes".into()
    } else if py_truthy(&p["isDraft"]) {
        "draft".into()
    } else {
        "open".into()
    };
    let title = p["title"].as_str().unwrap_or_default();
    let title: String = str::trim(&regex!(r"\s+").replace_all(title, " "))
        .chars()
        .take(300)
        .collect();
    let head = if py_truthy(&p["isCrossRepository"]) {
        Value::Null
    } else {
        p["headRefName"]
            .as_str()
            .filter(|h| !h.is_empty())
            .map_or(Value::Null, |h| json!(h))
    };
    let number = p["number"]
        .as_i64()
        .or_else(|| p["number"].as_str().and_then(crate::text::parse_int))?;
    Some(
        json!({"number": number, "title": title, "state": state, "url": p["url"].as_str().unwrap_or_default(), "head": head}),
    )
}

/// A repository's pull requests, read now if it's due (fresh: whether or not), else as last read.
pub(crate) fn pulls_read(repo: &str, fresh: bool) -> Option<Vec<Value>> {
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
            .then(|| serde_json::from_str::<Value>(&out).ok())
            .flatten()
            .and_then(|v| {
                v.as_array()
                    .map(|ps| ps.iter().map(pull_info).collect::<Option<Vec<_>>>())
            })
            .flatten()
            .map(dedupe);
        let t = now();
        let mut kept = pulls().lock().unwrap();
        let r = pulls_entry(&mut kept, repo);
        if let Some(prs) = prs {
            (r.prs, r.at, r.paused, r.out) = (Some(prs.clone()), t, 0.0, false);
            let _ = write_json(
                &pulls_path(repo),
                &json!({"at": serde_json::Value::from(t), "prs": prs, "out": false}),
            );
        } else if code == Some(4) || err.contains("gh auth login") {
            (r.out, r.at, r.paused) = (true, t, t + GITHUB_OUT_S);
            let _ = write_json(
                &pulls_path(repo),
                &json!({"at": serde_json::Value::from(t), "prs": [], "out": true}),
            );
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
pub(crate) fn valid_revs(revs: &Value) -> Option<Vec<String>> {
    revs.as_array().map(|revs| {
        revs.iter()
            .filter_map(Value::as_str)
            .filter(|r| !r.is_empty() && !r.starts_with('-'))
            .map(str::to_owned)
            .collect()
    })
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
) -> Value {
    let top = stripped(git(folder, &["rev-parse", "--show-toplevel"], 20, None));
    if top.is_empty() {
        return json!({"top": null, "folder": folder});
    }
    let fetched = if gh {
        json!(git_fetch(&top))
    } else {
        Value::Null
    };
    let checkouts = git_checkouts(&top);
    let mut entries: Vec<Value> = checkouts
        .iter()
        .cloned()
        .chain(git_remote_branches(&top))
        .collect();
    let real_top = realpath(&top);
    let mine = checkouts
        .iter()
        .find(|c| c["worktree"] == real_top.as_str())
        .and_then(|c| c["rev"].as_str())
        .map(str::to_owned);
    let mut picked: Vec<String> = picked.into_iter().filter(|r| !r.is_empty()).collect();
    let chat = transcript.map_or(json!({}), chat_git_events);
    let mut branches = (follow || picked.is_empty())
        .then(|| git_branch_list(&top, &entries, mine.as_deref(), &chat, None));
    let mut touched: Vec<String> = branches
        .iter()
        .flatten()
        .filter(|e| e["touched"] == true)
        .filter_map(|e| e["rev"].as_str().map(str::to_owned))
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
            checkouts
                .iter()
                .find(|c| c["name"].as_str().is_some_and(|n| has.contains(n)))
        };
        picked = if along.is_some() {
            touched.clone()
        } else {
            pick.and_then(|p| p["rev"].as_str())
                .map(str::to_owned)
                .into_iter()
                .collect()
        };
    }
    let known: HashSet<String> = entries
        .iter()
        .filter_map(|e| e["rev"].as_str().map(str::to_owned))
        .collect();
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
            touched = listed
                .iter()
                .filter(|e| e["touched"] == true)
                .filter_map(|e| e["rev"].as_str().map(str::to_owned))
                .collect();
            branches = Some(listed);
        }
        picked = if touched.is_empty() {
            vec![
                checkouts
                    .first()
                    .and_then(|c| c["rev"].as_str())
                    .unwrap_or("HEAD")
                    .to_owned(),
            ]
        } else {
            touched.clone()
        };
    }
    for r in &picked {
        if !known.contains(r) && r != "HEAD" {
            entries.push(
                json!({"rev": r, "name": r, "sha": null, "upstream": null, "ahead": 0, "behind": 0,
                "gone": false, "worktree": null, "label": r}),
            );
        }
    }
    let rev = picked[0].clone();
    let b = if picked.len() == 1 {
        entries.iter().find(|e| e["rev"] == rev.as_str()).cloned()
    } else {
        None
    };
    let upstream = b
        .as_ref()
        .and_then(|b| b["upstream"].as_str().map(str::to_owned));
    let parent = match &b {
        Some(b) if b["name"].as_str().is_some_and(|n| !n.is_empty()) => {
            git_parent_branch(&top, &rev, upstream.as_deref())
        }
        _ => Value::Null,
    };
    let revs: Vec<String> = if every {
        vec!["--branches".into(), "--remotes".into(), "--tags".into()]
    } else if picked.len() > 1 {
        picked.clone()
    } else {
        std::iter::once(rev.clone())
            .chain(parent["name"].as_str().map(str::to_owned))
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
        None => Value::Null,
    };
    let (mut own, mut theirs) = (Value::Null, Value::Null);
    if let Some(name) = parent["name"].as_str()
        && !every
    {
        let set = |range: String| -> Value {
            let listed: BTreeSet<String> = text_of(git(
                &top,
                &["rev-list", "--max-count=5000", &range],
                20,
                None,
            ))
            .split_whitespace()
            .map(str::to_owned)
            .collect();
            json!(listed)
        };
        own = set(format!("{name}..{rev}"));
        theirs = set(format!("{rev}..{name}"));
    }
    let repo = github_repo(&top);
    let branches = match branches {
        Some(branches) => branches,
        None => {
            let parents = parent["name"]
                .as_str()
                .filter(|_| b.is_some())
                .map(|n| (rev.as_str(), n));
            git_branch_list(&top, &entries, mine.as_deref(), &chat, parents)
        }
    };
    json!({"top": top, "folder": folder, "checkouts": checkouts, "branches": branches, "rev": rev, "picked": picked,
        "branch": b, "parent": parent, "commits": commits, "own": own, "theirs": theirs, "repo": repo,
        "gh_refresh": gh, "fetched": fetched, "pr": null, "every": every, "found": found, "revs": revs, "chat": chat,
        "then": then, "mine": mine, "limit": limit})
}
