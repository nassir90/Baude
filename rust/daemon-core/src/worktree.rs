//! A chat's folder that's gone (baudelib/worktree.py): a .claude/worktrees/<name> worktree (Claude Code's and Claude
//! Desktop's) made again from its branch, as Claude Desktop does when it resumes a session whose worktree it removed
//! as it archived it; else what to do instead, said in a line (Gone).

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::Duration,
};

use serde_json::{Value, json};

use crate::{
    lookup::tilde,
    procs,
    state::{expand, real},
    wording,
};

const MARK: &str = "/.claude/worktrees/";
const TAIL: u64 = 4 << 20;
static LOCK: Mutex<()> = Mutex::new(());

/// A chat's folder that isn't there and couldn't be made again: what to tell the user (said), why, and where to
/// carry on (folder, None if there's nowhere to say).
#[derive(Debug)]
pub(crate) struct Gone {
    pub said: String,
    pub why: String,
    pub folder: Option<String>,
}

impl Gone {
    fn new(why: String, folder: Option<&str>, in_project: bool) -> Self {
        let said = match folder {
            Some(f) if in_project => wording::say_with(
                "worktree.carry_on_in_project",
                &[("why", (&why).into()), ("folder", tilde(f).into())],
            ),
            Some(f) => wording::say_with(
                "worktree.carry_on",
                &[("why", (&why).into()), ("folder", tilde(f).into())],
            ),
            None => wording::say_with("worktree.carry_on_elsewhere", &[("why", (&why).into())]),
        };
        Gone {
            said,
            why,
            folder: folder.map(str::to_owned),
        }
    }
}

fn say(key: &str, args: &[(&str, &str)]) -> String {
    let args: Vec<(&str, Value)> = args.iter().map(|(k, v)| (*k, json!(v))).collect();
    wording::say(key, &args)
}

/// (its repository's folder, its name) for a path in a .claude/worktrees/<name> worktree.
pub(crate) fn split(path: &str) -> Option<(String, String)> {
    // (Windows paths read with / between their parts, as MARK has them)
    #[cfg(windows)]
    let path = &path.replace('\\', "/");
    let (repo, rest) = path.split_once(MARK)?;
    let name = rest.split('/').next().unwrap_or_default();
    (!repo.is_empty() && !name.is_empty()).then(|| (repo.to_owned(), name.to_owned()))
}

fn realpath(path: &str) -> String {
    real(&expand(path)).to_string_lossy().into_owned()
}

/// The Gone for a folder that's not there (nothing tried).
pub(crate) fn missing(path: &str) -> Gone {
    let path = realpath(path);
    match split(&path) {
        None => Gone::new(
            say("worktree.no_longer_exists", &[("path", &tilde(&path))]),
            None,
            false,
        ),
        Some((repo, name)) => {
            Gone::new(say("worktree.gone", &[("name", &name)]), Some(&repo), true)
        }
    }
}

/// git in root, as selfupdate.git runs it: what it printed, stripped, or None if it failed.
fn git(root: &str, args: &[&str], timeout: u64) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GCM_INTERACTIVE", "never");
    crate::platform::detach_std(&mut cmd);
    let out = procs::run(&mut cmd, None, Some(Duration::from_secs(timeout))).ok()?;
    (out.returncode() == 0).then(|| str::trim(&String::from_utf8_lossy(&out.stdout)).to_owned())
}

/// The branch the chat was on in the worktree at top, as its transcript last says (Claude Code's gitBranch).
fn transcript_branch(transcript: Option<&Path>, top: &str) -> Option<String> {
    let mut f = fs::File::open(transcript?).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(TAIL))).ok()?;
    let mut data = Vec::new();
    f.read_to_end(&mut data).ok()?;
    for line in data.split(|b| *b == b'\n').rev() {
        let Ok(rec) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let (cwd, branch) = (rec["cwd"].as_str(), rec["gitBranch"].as_str());
        if let (Some(cwd), Some(branch)) = (cwd, branch)
            && (cwd == top || cwd.starts_with(&format!("{top}/")))
            && !branch.is_empty()
            && branch != "HEAD"
        {
            return Some(branch.to_owned());
        }
    }
    None
}

/// {checkout's folder: its branch (None if detached)}, as git lists them.
fn checkouts(repo: &str) -> BTreeMap<String, Option<String>> {
    let mut out = BTreeMap::new();
    for block in git(repo, &["worktree", "list", "--porcelain"], 30)
        .unwrap_or_default()
        .split("\n\n")
    {
        let lines = crate::text::splitlines(block);
        if let Some(first) = lines.first().and_then(|l| l.strip_prefix("worktree ")) {
            let branch = lines
                .iter()
                .find_map(|l| l.strip_prefix("branch refs/heads/"))
                .map(str::to_owned);
            out.insert(realpath(first), branch);
        }
    }
    out
}

/// Makes the folder path is in again if it's a worktree that's gone: its branch checked out there again. The branch
/// it checked out, or None if path is there already; Gone if it can't be.
pub(crate) fn restore(path: &str, transcript: Option<&Path>) -> Result<Option<String>, Gone> {
    let path = realpath(path);
    if Path::new(&path).is_dir() {
        return Ok(None);
    }
    let Some((repo, name)) = split(&path) else {
        return Err(missing(&path));
    };
    let top = format!("{repo}{MARK}{name}");
    if !Path::new(&repo).is_dir() {
        return Err(Gone::new(
            say(
                "worktree.repo_gone",
                &[("repo", &tilde(&repo)), ("name", &name)],
            ),
            None,
            false,
        ));
    }
    let _held = LOCK.lock().unwrap();
    if Path::new(&path).is_dir() {
        return Ok(None);
    }
    if git(&repo, &["rev-parse", "--git-dir"], 30).is_none() {
        return Err(Gone::new(
            say(
                "worktree.not_a_repo",
                &[("name", &name), ("repo", &tilde(&repo))],
            ),
            Some(&repo),
            false,
        ));
    }
    let trees = checkouts(&repo);
    let stale = trees.contains_key(&top);
    let mut tried: Vec<String> = Vec::new();
    let candidates = [
        transcript_branch(transcript, &top),
        trees.get(&top).cloned().flatten(),
        Some(format!("claude/{name}")),
        Some(format!("worktree-{name}")),
        Some(name.clone()),
    ];
    for branch in candidates.into_iter().flatten().filter(|b| !b.is_empty()) {
        if tried.contains(&branch) {
            continue;
        }
        tried.push(branch.clone());
        if git(
            &repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
            30,
        )
        .is_none()
        {
            continue;
        }
        if let Some(there) = trees
            .iter()
            .find(|(t, b)| b.as_deref() == Some(branch.as_str()) && **t != top)
            .map(|(t, _)| t)
        {
            let said = say(
                "worktree.branch_elsewhere",
                &[
                    ("name", &name),
                    ("branch", &branch),
                    ("path", &tilde(there)),
                ],
            );
            return Err(Gone::new(said, Some(there), false));
        }
        let mut args = vec!["worktree", "add"];
        if stale {
            args.push("-f");
        }
        args.extend([top.as_str(), branch.as_str()]);
        let made = git(&repo, &args, 120).is_some();
        if made || Path::new(&top).is_dir() {
            if !Path::new(&path).is_dir() {
                let said = say(
                    "worktree.back_without",
                    &[
                        ("name", &name),
                        ("branch", &branch),
                        ("path", &tilde(&path)),
                    ],
                );
                return Err(Gone::new(said, Some(&top), false));
            }
            return Ok(Some(branch));
        }
        return Err(Gone::new(
            say(
                "worktree.checkout_failed",
                &[("name", &name), ("branch", &branch)],
            ),
            Some(&repo),
            true,
        ));
    }
    Err(Gone::new(
        say("worktree.branch_gone", &[("name", &name)]),
        Some(&repo),
        true,
    ))
}

/// The note a session's watchers get when its worktree was made again.
/// (Claude Code's stream-json: a note as the chat's agent would say it, passed on unread)
pub(crate) fn note(path: &str, branch: &str) -> Value {
    let name = split(&realpath(path)).map_or_else(
        || {
            PathBuf::from(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        },
        |(_, n)| n,
    );
    json!({"type": "_note", "text": format!("worktree {name} was removed: made again from its branch {branch}")})
}

/// The error a request whose chat's folder is gone is answered with: what to do, said as it is, and why and where.
pub(crate) fn refused(req: crate::server::Req, gone: &Gone) -> baude_wire::types::Error {
    use baude_wire::types as wire;
    wire::Error {
        req,
        error: gone.said.clone(),
        plain: Some(true),
        gone: Some(wire::GoneFolder {
            why: Some(gone.why.to_owned()),
            folder: Some(gone.folder.clone()),
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod made_again {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn a_removed_worktree_is_made_again_from_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        let repo = real(dir.path()).join("repo");
        fs::create_dir(&repo).unwrap();
        run(&repo, &["init", "-q"]);
        run(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
        let top = repo.join(".claude/worktrees/feat");
        run(&repo, &["worktree", "add", "-q", "-b", "claude/feat", top.to_str().unwrap()]);
        fs::create_dir(top.join("src")).unwrap();
        fs::write(top.join("src/keep"), "").unwrap();
        run(&top, &["add", "src/keep"]);
        run(&top, &["commit", "-q", "-m", "work"]);
        let inner = top.join("src");
        // (its folder removed by hand: git still lists it, stale)
        fs::remove_dir_all(&top).unwrap();
        assert_eq!(restore(inner.to_str().unwrap(), None).unwrap(), Some("claude/feat".to_owned()));
        assert!(inner.join("keep").is_file(), "its branch's work back");
        assert_eq!(restore(inner.to_str().unwrap(), None).unwrap(), None, "there already");
        // (removed as git does: made again too)
        run(&repo, &["worktree", "remove", top.to_str().unwrap()]);
        assert_eq!(restore(top.to_str().unwrap(), None).unwrap(), Some("claude/feat".to_owned()));
        // (a branch nobody has: said so)
        let other = repo.join(".claude/worktrees/none");
        assert!(restore(other.to_str().unwrap(), None).is_err());
    }
}
