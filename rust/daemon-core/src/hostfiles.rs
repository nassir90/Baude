//! What a head elsewhere reads of a session's folder here (baudelib/hostfiles.py): its folders listed (list_dir), its
//! git history, the Git page's whole read, a commit and its diff, GitHub's pull requests (git), and the names Signal's
//! glossary has for it (signal_names). Each only inside one of this host's sessions' folders (git's log also of this
//! host's own checkout). Nothing is written; only git's page and pulls fetch (when asked) and ask gh.

use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::Duration,
};

use baude_wire::{Integer, types as wire};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    gitread::{self, git as quiet_git},
    hostops::Failure,
    server::Host,
    state::{expand, real, truthy},
    wording,
};

const DIR_LIMIT: usize = 2000;
const LOG_LIMIT: i64 = 200;
const DIFF_LIMIT: usize = 400_000;
const OUT_LIMIT: usize = 4_000_000;
const FILES_LIMIT: usize = 500;
const FIELDS: &str = "%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%D%x1f%s";
const PAGE_STEP: i64 = 50;
const PAGE_LIMIT: i64 = 1000;
const CARD_PRS: usize = 10;

fn say(key: &str) -> String {
    wording::say(key, &[])
}

/// Python's `str(x or "")`.
fn or_empty(v: &Value) -> String {
    if truthy(v) {
        crate::text::str_of(v)
    } else {
        String::new()
    }
}

/// git's output (its first limit bytes: stopped past that), or Err(why) if it failed (hostfiles._git).
fn host_git(cwd: &str, args: &[&str], timeout: u64, limit: usize) -> Result<String, String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| crate::state::os_text(&e, Some(Path::new("git"))))?;
    let pid = child.id();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if done_rx.recv_timeout(Duration::from_secs(timeout)).is_err() {
            crate::platform::kill_pid(pid);
        }
    });
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let err_reader = std::thread::spawn(move || {
        let mut err = Vec::new();
        let _ = (&mut stderr).take(65536).read_to_end(&mut err);
        err
    });
    let (mut out, mut cut, mut buf) = (Vec::new(), false, vec![0; 65536]);
    while out.len() <= limit {
        match stdout.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    if out.len() > limit {
        cut = true;
        out.truncate(limit);
        let _ = child.kill();
    }
    drop(stdout);
    let err = err_reader.join().unwrap_or_default();
    let code = child.wait().ok().and_then(|s| s.code());
    let _ = done_tx.send(());
    let text = String::from_utf8_lossy(&out).into_owned();
    if code != Some(0) && !cut {
        let said = String::from_utf8_lossy(&err);
        let said = str::trim(&said);
        return Err(if !said.is_empty() {
            said.to_owned()
        } else if !str::trim(&text).is_empty() {
            str::trim(&text).to_owned()
        } else {
            say("host_errors.git_failed")
        });
    }
    Ok(text)
}

fn git_text(cwd: &str, args: &[&str]) -> Option<String> {
    host_git(cwd, args, 20, OUT_LIMIT).ok()
}

/// path (absolute, ~ its home's) made real; a ValueError if it isn't absolute.
fn real_of(path: Option<&str>) -> Result<String, Failure> {
    match path.map(expand).filter(|p| p.is_absolute()) {
        Some(p) => Ok(real(&p).to_string_lossy().into_owned()),
        None => Err(Failure::value(say("host_errors.not_absolute"))),
    }
}

/// path made real, if it's in one of the server's sessions' folders (or, checkout, its own code's).
fn inside(host: &Host, path: Option<&str>, checkout: bool) -> Result<String, Failure> {
    let real_path = real_of(path)?;
    let server = host.lock().unwrap();
    let within = server.sessions.values().any(|s| {
        Some(s.meta.cwd.as_str())
            .filter(|c| !c.is_empty())
            .is_some_and(|cwd| Path::new(&real_path).starts_with(real(Path::new(cwd))))
    });
    if within || checkout && real_path == real(&server.checkout).to_string_lossy() {
        return Ok(real_path);
    }
    Err(Failure::value(say("host_errors.not_in_session_folder")))
}

/// list_dir {path}: any folder's entries, folders first then by name (.git left out).
pub(crate) fn list_dir(asked: &wire::ListDir) -> Result<wire::Dir, Failure> {
    let path = asked.path.clone();
    let real_path = real_of(path.as_deref())?;
    let mut entries: Vec<(String, PathBuf)> = match fs::read_dir(&real_path) {
        Ok(it) => it
            .filter_map(Result::ok)
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .filter(|(name, _)| name != ".git")
            .collect(),
        Err(e) => {
            let said = e.to_string();
            let said = said.split(" (os error ").next().unwrap_or_default().to_owned();
            return Ok(wire::Dir { path, entries: Some(Vec::new()), error: Some(said), ..Default::default() });
        }
    };
    entries.sort_by_cached_key(|(name, p)| (!p.is_dir(), str::to_lowercase(name)));
    entries.truncate(DIR_LIMIT);
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    let ignored: Vec<String> = crate::procs::run(
        Command::new("git").args(["-C", &real_path, "check-ignore", "--stdin", "-z"]),
        Some(names.join("\0").as_bytes()),
        Some(Duration::from_secs(10)),
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).split('\0').filter(|n| !n.is_empty()).map(str::to_owned).collect())
    .unwrap_or_default();
    let mut out = Vec::new();
    for (name, p) in &entries {
        let dir = p.is_dir();
        let size = if dir {
            None
        } else {
            match fs::metadata(p) {
                Ok(m) => Some(Integer::from(m.len() as i64)),
                Err(_) => continue,
            }
        };
        out.push(wire::DirEntry { name: Some(name.clone()), dir: Some(dir), size, ignored: Some(ignored.contains(name)) });
    }
    Ok(wire::Dir { path, entries: Some(out), more: Some(entries.len() == DIR_LIMIT), ..Default::default() })
}

fn commits(text: &str) -> Vec<wire::Commit> {
    crate::text::splitlines(text)
        .into_iter()
        .filter_map(|line| {
            let p: Vec<&str> = line.split('\x1f').collect();
            (p.len() == 7).then(|| wire::Commit {
                sha: Some(p[0].to_owned()),
                parents: Some(crate::text::words(p[1]).into_iter().map(str::to_owned).collect()),
                author: Some(p[2].to_owned()),
                email: Some(p[3].to_owned()),
                at: Some(crate::text::parse_int(p[4]).unwrap_or(0).into()),
                refs: Some(p[5].split(',').map(str::trim).filter(|r| !r.is_empty()).map(str::to_owned).collect()),
                subject: Some(p[6].to_owned()),
                ..Default::default()
            })
        })
        .collect()
}

fn ahead(cwd: &str, a: &str, b: &str) -> Option<(i64, i64)> {
    let out = git_text(cwd, &["rev-list", "--left-right", "--count", &format!("{a}...{b}")])?;
    let parts = crate::text::words(&out);
    if parts.len() != 2 {
        return None;
    }
    Some((crate::text::parse_int(parts[0])?, crate::text::parse_int(parts[1])?))
}

fn repo_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[\w.-]+/[\w.-]+$").unwrap())
}

fn hex_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[0-9a-fA-F]{4,64}$").unwrap())
}

fn signed_in(fresh: bool) -> bool {
    gitread::gh_state(fresh).0 == "signed_in"
}

/// A git answer saying what was asked.
fn said(what: &str) -> Said {
    Said { what: Some(what.to_owned()), ..Default::default() }
}

type Said = wire::GitReply;

fn pulls(host: &Host, g: &wire::Git) -> Result<Said, Failure> {
    let cwd = inside(host, g.cwd.as_deref(), false)?;
    let mut repo = g.repo.as_deref().filter(|r| repo_re().is_match(r)).map(str::to_owned);
    if repo.is_none() {
        repo = git_text(&cwd, &["rev-parse", "--show-toplevel"])
            .filter(|t| !t.is_empty())
            .and_then(|top| gitread::github_repo(str::trim(&top)));
    }
    let Some(repo) = repo else {
        return Ok(Said { repo: Some(None), prs: Some(None), gh: Some(false), ..said("pulls") });
    };
    let fresh = g.fresh == Some(true);
    let mut reply = Said {
        prs: Some(gitread::pulls_read(&repo, fresh)),
        gh: Some(gitread::gh_path().is_some() && !gitread::pulls_signed_out()),
        repo: Some(Some(repo.clone())),
        ..said("pulls")
    };
    let head = g.head.as_deref().filter(|h| !h.starts_with('-') && !h.is_empty());
    let people = g.people == Some(true);
    if head.is_some() || people {
        let signed = signed_in(fresh);
        reply.signed_in = Some(signed);
        if signed && let Some(head) = head {
            let found: Option<Vec<gitread::GhPull>> = gitread::gh_json(&[
                "pr", "list", "--repo", &repo, "--head", head, "--state", "all", "--limit", "1", "--json",
                "number,title,state,url",
            ]);
            if let Some(p) = found.and_then(|l| l.into_iter().next())
                && let Some(number) = p.number
            {
                reply.pr = Some(Some(wire::PullInfo {
                    number: Some(number.into()),
                    title: Some(p.title.unwrap_or_default()),
                    state: Some(p.state.unwrap_or_default().to_lowercase()),
                    url: Some(p.url.unwrap_or_default()),
                    head: Some(None),
                }));
            }
        }
        if signed && people {
            reply.avatars = Some(gitread::avatar_list(&repo));
        }
    }
    Ok(reply)
}

fn page(host: &Host, g: &wire::Git, cwd: &str) -> Result<Said, Failure> {
    let transcript = {
        let server = host.lock().unwrap();
        g.session.as_deref().and_then(|sid| server.sessions.get(sid)).and_then(|s| s.transcript(&server.dir))
    };
    let then = g.then.as_deref().filter(|t| hex_re().is_match(t));
    let asked = g.limit.as_ref().and_then(Integer::as_i64).unwrap_or(PAGE_STEP);
    let limit = ((asked.clamp(1, PAGE_LIMIT) + PAGE_STEP - 1) / PAGE_STEP * PAGE_STEP) as usize;
    let follow = g.follow != Some(false);
    let Some(res) = gitread::gather(
        cwd,
        transcript.as_deref(),
        gitread::valid_revs(g.revs.as_ref()).unwrap_or_default(),
        follow,
        g.every == Some(true),
        then,
        g.fetch == Some(true),
        limit,
    ) else {
        return Ok(Said { folder: Some(cwd.to_owned()), error: Some(say("host_errors.not_a_repo")), ..said("page") });
    };
    let events = &res.chat.events;
    let mut heads: Vec<String> = res.mine.iter().cloned().collect();
    for ev in events {
        if matches!(ev.kind, "commit" | "push")
            && let Some(branch) = ev.branch.as_ref().filter(|b| !b.is_empty())
            && !heads.contains(branch)
        {
            heads.push(branch.clone());
        }
    }
    let mut opened: Vec<i64> = Vec::new();
    for ev in events.iter().filter(|e| e.kind == "pr") {
        if let Some(m) = gitread::chat_pr_url().captures(ev.url.as_deref().unwrap_or_default())
            && res.repo.as_ref().is_some_and(|r| m[1].to_lowercase() == r.to_lowercase())
            && let Some(n) = crate::text::parse_int(&m[2])
            && !opened.contains(&n)
        {
            opened.push(n);
        }
    }
    let prs = res.repo.as_deref().and_then(gitread::pulls_states);
    let branches = res
        .branches
        .into_iter()
        .map(|b| wire::Branch { remote: Some(b.remote == Some(true)), touched: Some(b.touched == Some(true)), ..b })
        .collect();
    let made = events
        .iter()
        .filter(|e| e.kind == "commit")
        .map(|e| wire::GitMade {
            sha: e.sha.clone(),
            subject: Some(e.subject.clone()),
            tool_use_id: e.tool_use_id.clone(),
            branch: Some(e.branch.clone()),
        })
        .collect();
    let links = transcript
        .as_deref()
        .map(gitread::chat_pr_links)
        .unwrap_or_default()
        .into_iter()
        .map(|(r, n)| wire::PullLink { repo: Some(r), number: Some(n.into()) })
        .collect();
    let more = res.commits.len() >= limit;
    Ok(Said {
        top: Some(res.top),
        folder: Some(cwd.to_owned()),
        branches: Some(branches),
        picked: Some(res.picked),
        rev: Some(res.rev),
        mine: Some(res.mine),
        branch: res.branch,
        parent: Some(res.parent),
        commits: Some(res.commits),
        own: Some(res.own.unwrap_or_default().into_iter().collect()),
        theirs: Some(res.theirs.unwrap_or_default().into_iter().collect()),
        revs: Some(res.revs.into_iter().filter(|r| !r.starts_with("--")).collect()),
        repo: Some(res.repo),
        every: Some(res.every),
        fetched: Some(res.fetched),
        found: Some(res.found),
        more: Some(more),
        made: Some(made),
        heads: Some(heads),
        opened: Some(opened.into_iter().map(Integer::from).collect()),
        links: Some(links),
        prs: Some(prs),
        ..said("page")
    })
}

fn card_github(top: &str, sha: &str) -> Result<Said, Failure> {
    /// GitHub's commit, and the pull requests it's in (their fields read here).
    #[derive(Deserialize)]
    struct OnGithub {
        author: Option<Login>,
    }
    #[derive(Deserialize)]
    struct Login {
        login: Option<String>,
    }
    #[derive(Deserialize)]
    struct Pull {
        number: Option<i64>,
        title: Option<String>,
        state: Option<String>,
        merged_at: Option<String>,
        html_url: Option<String>,
    }
    let mut reply = Said { sha: Some(sha.to_owned()), ..said("card") };
    let Some(repo) = gitread::github_repo(top) else {
        return Ok(reply);
    };
    if !hex_re().is_match(sha) || !signed_in(false) {
        return Ok(reply);
    }
    let on_github: Option<OnGithub> = gitread::gh_json(&["api", &format!("repos/{repo}/commits/{sha}")]);
    if let Some(login) = on_github.and_then(|c| c.author).and_then(|a| a.login).filter(|l| !l.is_empty()) {
        reply.login = Some(Some(login));
    }
    let found: Option<Vec<Value>> = gitread::gh_json(&["api", &format!("repos/{repo}/commits/{sha}/pulls")]);
    let prs = found
        .unwrap_or_default()
        .into_iter()
        .take(CARD_PRS)
        .filter_map(|p| serde_json::from_value::<Pull>(p).ok())
        .map(|p| wire::PullInfo {
            number: p.number.map(Integer::from),
            title: Some(p.title.unwrap_or_default()),
            state: Some(if p.merged_at.is_some_and(|m| !m.is_empty()) {
                "merged".into()
            } else {
                p.state.unwrap_or_default()
            }),
            url: Some(p.html_url.unwrap_or_default()),
            head: Some(None),
        })
        .collect();
    reply.prs = Some(Some(prs));
    Ok(reply)
}

fn card(top: &str, sha: &str) -> Result<Said, Failure> {
    let Some(d) = gitread::git_commit_card(top, sha) else {
        return Ok(Said { error: Some(wording::say_with("git.no_commit", &[("sha", sha.into())])), ..said("card") });
    };
    let refs = host_git(
        top,
        &["for-each-ref", "--contains", &d.sha, "--format=%(refname)", "refs/heads", "refs/remotes"],
        20,
        20_000,
    )
    .unwrap_or_default();
    let refs = crate::text::words(&refs);
    let remotes: Vec<String> = refs
        .iter()
        .filter(|r| r.starts_with("refs/remotes/") && !r.ends_with("/HEAD"))
        .map(|r| r.trim_start_matches("refs/remotes/").to_owned())
        .collect();
    let url = gitread::github_repo(top)
        .filter(|_| !remotes.is_empty())
        .map(|repo| format!("https://github.com/{repo}/commit/{}", d.sha));
    let more_files = d.files.len() > FILES_LIMIT;
    Ok(Said {
        on: Some(refs.iter().filter_map(|r| r.strip_prefix("refs/heads/")).map(str::to_owned).collect()),
        remotes: Some(remotes),
        url: url.map(Some),
        parents: Some(d.parents),
        author: Some(d.author),
        email: Some(d.email),
        at: Some(d.at.into()),
        ct: Some(d.ct.into()),
        committer: Some(d.committer),
        message: Some(d.message),
        files: Some(d.files.into_iter().take(FILES_LIMIT).collect()),
        more_files: Some(more_files),
        login: Some(d.login),
        sha: Some(d.sha),
        ..said("card")
    })
}

/// git {cwd, what, ...}: log, card, diff, page or pulls.
pub(crate) fn git(host: &Host, g: &wire::Git) -> Result<Said, Failure> {
    use wire::GitWhat as W;
    let Some(what) = g.what else {
        return Ok(Said { error: Some("git takes log, card, diff, page or pulls".into()), ..Default::default() });
    };
    let name = serde_json::to_value(what).ok().and_then(|w| w.as_str().map(str::to_owned)).unwrap_or_default();
    if what == W::Pulls {
        return pulls(host, g);
    }
    let cwd = inside(host, g.cwd.as_deref(), what == W::Log)?;
    if let Some(missing) = crate::deps::missing("git") {
        let folder = (what == W::Page).then(|| cwd.clone());
        return Ok(Said { folder, missing: Some(missing), ..said(&name) });
    }
    if what == W::Page {
        return page(host, g, &cwd);
    }
    let Ok(top) = host_git(&cwd, &["rev-parse", "--show-toplevel"], 20, OUT_LIMIT) else {
        return Ok(Said { error: Some(say("host_errors.not_a_repo")), ..said(&name) });
    };
    let top = str::trim(&top).to_owned();
    let int = |n: &Option<Integer>, default: i64| n.as_ref().and_then(Integer::as_i64).filter(|n| *n != 0).unwrap_or(default);
    if what == W::Log {
        let limit = int(&g.limit, 50).clamp(1, LOG_LIMIT);
        let skip = int(&g.skip, 0).max(0);
        let every = g.every == Some(true);
        let revs = gitread::valid_revs(g.revs.as_ref());
        if revs.is_some() || every {
            let revs = if every {
                vec!["--branches".into(), "--remotes".into(), "--tags".into()]
            } else {
                revs.unwrap_or_default()
            };
            let commits = gitread::git_log(&top, &revs, limit as usize, skip as usize, g.first_parent == Some(true));
            let more = commits.len() as i64 >= limit;
            return Ok(Said {
                top: Some(top),
                commits: Some(commits),
                skip: Some(skip.into()),
                more: Some(more),
                ..said(&name)
            });
        }
        let rev = g.rev.as_deref().filter(|r| !r.starts_with('-') && !r.is_empty()).unwrap_or("HEAD");
        let (n, skipped) = (limit.to_string(), skip.to_string());
        let log = match host_git(
            &cwd,
            &["log", &format!("--format={FIELDS}"), "-n", &n, "--skip", &skipped, rev, "--"],
            20,
            OUT_LIMIT,
        ) {
            Ok(log) => log,
            Err(err) => return Ok(Said { error: Some(err), ..said(&name) }),
        };
        let line = |args: &[&str]| str::trim(&git_text(&cwd, args).unwrap_or_default()).to_owned();
        let branch_name = line(&["rev-parse", "--abbrev-ref", "HEAD"]);
        let upstream = line(&["rev-parse", "--abbrev-ref", "@{upstream}"]);
        let counts = (!upstream.is_empty()).then(|| ahead(&cwd, "HEAD", "@{upstream}")).flatten();
        let branch = wire::Branch {
            name: Some((!branch_name.is_empty()).then_some(branch_name)),
            ahead: counts.map(|c| c.0.into()),
            behind: counts.map(|c| c.1.into()),
            upstream: Some((!upstream.is_empty()).then_some(upstream)),
            ..Default::default()
        };
        let more = log.matches('\n').count() as i64 >= limit;
        return Ok(Said {
            top: Some(top),
            branch: Some(branch),
            commits: Some(commits(&log)),
            skip: Some(skip.into()),
            more: Some(more),
            ..said(&name)
        });
    }
    let Some(sha) = g.sha.as_deref().filter(|s| !s.is_empty() && !s.starts_with('-')) else {
        return Ok(Said { error: Some("a commit's sha, please".into()), ..said(&name) });
    };
    if what == W::Card {
        return if g.github == Some(true) { card_github(&top, sha) } else { card(&top, sha) };
    }
    let path = g.path.clone();
    let mut args = vec!["show", "--format=", sha, "--"];
    args.extend(path.as_deref().filter(|p| !p.is_empty()));
    let diff = match host_git(&cwd, &args, 20, DIFF_LIMIT + 1) {
        Ok(diff) => diff,
        Err(err) => return Ok(Said { error: Some(err), ..said(&name) }),
    };
    let truncated = diff.chars().count() > DIFF_LIMIT;
    Ok(Said {
        sha: Some(sha.to_owned()),
        path: Some(path),
        text: Some(diff.chars().take(DIFF_LIMIT).collect()),
        truncated: Some(truncated),
        ..said(&name)
    })
}

// ---- Signal's glossary

const SCOPE_MARKERS: [&str; 5] = [
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "package.json",
    "tsconfig.json",
];

#[derive(Clone)]
struct Place {
    store: PathBuf,
    checkout: String,
    scope: String,
    top: Option<String>,
}

/// Where a folder's names are kept, and which are its own (lookup.signal_place).
fn signal_place(folder: &str) -> Place {
    static PLACES: OnceLock<Mutex<HashMap<String, Place>>> = OnceLock::new();
    let places = PLACES.get_or_init(Default::default);
    let folder = real(Path::new(folder)).to_string_lossy().into_owned();
    if let Some(place) = places.lock().unwrap().get(&folder) {
        return place.clone();
    }
    let top = str::trim(
        &quiet_git(&folder, &["rev-parse", "--show-toplevel"], 20, None).unwrap_or_default(),
    )
    .to_owned();
    let place = if top.is_empty() {
        Place {
            store: Path::new(&folder).join(".baude"),
            checkout: String::new(),
            scope: String::new(),
            top: None,
        }
    } else {
        let top = real(Path::new(&top)).to_string_lossy().into_owned();
        let common = quiet_git(&folder, &["rev-parse", "--git-common-dir"], 20, None)
            .unwrap_or_else(|| ".git".into());
        let common = real(&Path::new(&folder).join(str::trim(&common)))
            .to_string_lossy()
            .into_owned();
        let main = if Path::new(&common).file_name().is_some_and(|n| n == ".git") {
            Path::new(&common)
                .parent()
                .map_or(String::new(), |p| p.to_string_lossy().into_owned())
        } else {
            top.clone()
        };
        let (mut scope, mut d) = (String::new(), folder.clone());
        while d.starts_with(&format!("{top}/")) {
            if SCOPE_MARKERS.iter().any(|m| Path::new(&d).join(m).exists()) {
                scope = d[top.len() + 1..].to_owned();
                break;
            }
            d = Path::new(&d)
                .parent()
                .map_or(String::new(), |p| p.to_string_lossy().into_owned());
        }
        let checkout = if main == top {
            String::new()
        } else {
            top.clone()
        };
        Place {
            store: Path::new(&main).join(".baude"),
            checkout,
            scope,
            top: Some(top),
        }
    };
    places.lock().unwrap().insert(folder, place.clone());
    place
}

fn kind_name(kind: &str) -> String {
    say(match kind {
        "file" => "lookup.file",
        "commit" => "lookup.commit",
        "branch" => "lookup.branch",
        "pr" => "lookup.pull_request",
        "env" => "lookup.env_var",
        "constant" => "lookup.constant",
        "symbol" => "lookup.code_symbol",
        "config" => "lookup.config_key",
        "service" => "lookup.service",
        "k8s" => "lookup.kubernetes_object",
        "package" => "lookup.package",
        "cli" => "common.command",
        "external" => "lookup.external_tool",
        "tool" => "lookup.tool",
        "subagent" => "lookup.subagent_type",
        "skill" => "lookup.skill",
        "route" => "lookup.http_route",
        _ => "common.name",
    })
}

/// An ISO time as local '17 Oct 2026, 14:03' (lookup.ref_date).
fn ref_date(iso: &Value) -> String {
    let Some(iso) = iso.as_str().filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let fixed = iso.replace('Z', "+00:00");
    let zoned = fixed
        .parse::<jiff::Timestamp>()
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()))
        .or_else(|_| {
            fixed
                .parse::<jiff::civil::DateTime>()
                .and_then(|d| d.to_zoned(jiff::tz::TimeZone::system()))
        });
    match zoned {
        Ok(z) => z.strftime("%-d %b %Y, %H:%M").to_string(),
        Err(_) => iso.to_owned(),
    }
}

fn get_str(d: &Value, key: &str, default: &str) -> String {
    d.get(key).map_or(default.to_owned(), crate::text::str_of)
}

/// One line on what a name is (lookup.Ref.summary).
fn summary(
    kind: &str,
    status: &str,
    canonical: &str,
    reason: &str,
    d: &Value,
    locations: &[Value],
) -> String {
    match status {
        "pending" => return say("lookup.looking_it_up"),
        "not_found" => return format!("Not found: {reason}"),
        "stale" => {
            let t = say("lookup.stale");
            let mut chars = t.chars();
            let first: String = chars
                .next()
                .map(|c| c.to_lowercase().collect())
                .unwrap_or_default();
            return format!("Stale: {first}{}", chars.as_str());
        }
        _ => {}
    }
    if truthy(&d["plain"]) {
        return say("lookup.plain");
    }
    if status == "ambiguous" {
        let n = wording::Arg::from(locations.len());
        if truthy(&d["pick"]) {
            return wording::say_with(
                "lookup.matches_pick",
                &[
                    ("n", n.clone()),
                    ("pick", d["pick"].clone().into()),
                    ("why", reason.into()),
                ],
            );
        }
        return wording::say_with("lookup.matches", &[("n", n.clone()), ("why", reason.into())]);
    }
    let description = |d: &Value| -> String {
        if truthy(&d["description"]) {
            format!(
                " · {}",
                crate::text::str_of(&d["description"])
                    .chars()
                    .take(90)
                    .collect::<String>()
            )
        } else {
            String::new()
        }
    };
    match kind {
        "commit" => {
            return format!(
                "{} ({}, +{} −{})",
                get_str(d, "subject", ""),
                ref_date(&d["date"]),
                get_str(d, "added", "0"),
                get_str(d, "removed", "0")
            );
        }
        "branch" => return format!("{} ({})", get_str(d, "subject", ""), ref_date(&d["date"])),
        "pr" => {
            let state = if truthy(&d["state"]) {
                crate::text::str_of(&d["state"])
            } else {
                say("lookup.on_github")
            };
            return format!(
                "#{} {} ({state})",
                get_str(d, "number", "None"),
                or_empty(&d["title"])
            )
            .replace("  ", " ");
        }
        "env" => {
            let mut counts: Vec<(String, usize)> = Vec::new();
            for loc in locations {
                let role = crate::text::str_of(&loc["role"]);
                match counts.iter_mut().find(|(r, _)| *r == role) {
                    Some(c) => c.1 += 1,
                    None => counts.push((role, 1)),
                }
            }
            let said: Vec<String> = ["secret source", "set", "read"]
                .iter()
                .filter_map(|r| {
                    counts
                        .iter()
                        .find(|(c, _)| c == r)
                        .map(|(_, n)| format!("{n} {r}"))
                })
                .collect();
            let counts = if said.is_empty() {
                say("lookup.env_var_mentioned")
            } else {
                said.join(", ")
            };
            return wording::say_with("lookup.env_var_counts", &[("counts", counts.into())]);
        }
        "tool" => {
            let n = d["input"].as_array().map_or(0, Vec::len);
            let name = if truthy(&d["tool"]) {
                crate::text::str_of(&d["tool"])
            } else {
                canonical.to_owned()
            };
            let head = if truthy(&d["input"]) {
                wording::say_with(
                    "lookup.tool_inputs",
                    &[("name", name.into()), ("n", n.into())],
                )
            } else {
                wording::say_with("lookup.tool_named", &[("name", name.into())])
            };
            return head + &description(d);
        }
        "subagent" | "skill" => {
            return format!("{} {canonical}{}", kind_name(kind), description(d));
        }
        _ => {}
    }
    if matches!(kind, "service" | "k8s" | "package" | "cli" | "external")
        || truthy(&d["note"]) && locations.is_empty()
    {
        let where_ = locations.first().map_or(String::new(), |loc| {
            let path = crate::text::str_of(&loc["path"]);
            let path = if path.starts_with('/') {
                path.rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            } else {
                path
            };
            let line = if truthy(&loc["line"]) {
                format!(":{}", crate::text::str_of(&loc["line"]))
            } else {
                String::new()
            };
            format!(" ({path}{line})")
        });
        let head = if truthy(&d["note"]) {
            crate::text::str_of(&d["note"])
        } else {
            kind_name(kind)
        };
        return head + &where_;
    }
    if matches!(kind, "constant" | "route" | "symbol" | "config")
        && let Some(loc) = locations.first()
    {
        let mut where_ = crate::text::str_of(&loc["path"]);
        if truthy(&loc["line"]) {
            where_ += &format!(":{}", crate::text::str_of(&loc["line"]));
        }
        if truthy(&loc["note"]) {
            where_ += &format!(" ({})", crate::text::str_of(&loc["note"]));
        }
        let role = crate::text::capitalize(&crate::text::str_of(&loc["role"]));
        if truthy(&loc["rev"]) {
            return wording::say_with(
                "lookup.located_on",
                &[
                    ("role", role.into()),
                    ("where", where_.into()),
                    ("rev", loc["rev"].clone().into()),
                ],
            );
        }
        return wording::say_with(
            "lookup.located",
            &[("role", role.into()), ("where", where_.into())],
        );
    }
    canonical.to_owned()
}

fn sql_value(v: rusqlite::types::ValueRef) -> Value {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => serde_json::Value::from(f),
        ValueRef::Text(t) | ValueRef::Blob(t) => json!(String::from_utf8_lossy(t)),
    }
}

/// One of the glossary's names for the folder, as its row has it.
struct Row {
    id: i64,
    surface: String,
    kind: String,
    canonical: Option<String>,
    status: Option<String>,
    reason: Option<String>,
    /// Signal's own about it (its kind's fields: JSON as Signal keeps it).
    data: Option<String>,
}

/// signal_names {cwd, session?}: the names Signal's glossary has for the folder, read as they are.
pub(crate) fn signal_names(host: &Host, asked: &wire::SignalNames) -> Result<wire::SignalNamesReply, Failure> {
    let cwd = inside(host, asked.cwd.as_deref(), false)?;
    let place = signal_place(&cwd);
    let db = place.store.join("signal.db");
    let root = place.top.clone().unwrap_or_else(|| cwd.clone());
    if !db.exists() {
        return Ok(wire::SignalNamesReply {
            glossary: Some(None),
            root: Some(Some(root)),
            refs: Some(Vec::new()),
            ..Default::default()
        });
    }
    let glossary = db.to_string_lossy().into_owned();
    let answer = |refs: Vec<wire::SignalRef>, error: Option<String>| wire::SignalNamesReply {
        glossary: Some(Some(glossary.clone())),
        root: Some(Some(root.clone())),
        refs: Some(refs),
        error,
        ..Default::default()
    };
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    let con = match rusqlite::Connection::open_with_flags(format!("file:{glossary}?mode=ro"), flags) {
        Ok(con) => con,
        Err(e) => return Ok(answer(Vec::new(), Some(e.to_string()))),
    };
    let _ = con.busy_timeout(Duration::from_secs(5));
    let read = || -> Result<Vec<wire::SignalRef>, String> {
        let mut q = "SELECT e.id, a.surface, e.kind, e.canonical, e.status, e.reason, e.data FROM alias a JOIN entity e \
                     ON e.id = a.entity_id WHERE a.checkout = ? AND a.scope = ?"
            .to_owned();
        let mut args: Vec<String> = vec![place.checkout.clone(), place.scope.clone()];
        let sessions: Vec<String> =
            [&asked.session, &asked.cli_id].into_iter().flatten().filter(|s| !s.is_empty()).cloned().collect();
        if !sessions.is_empty() {
            let marks = vec!["?"; sessions.len()].join(",");
            q += &format!(" AND e.id IN (SELECT entity_id FROM mention WHERE session IN ({marks}))");
            args.extend(sessions);
        }
        q += " ORDER BY e.kind, a.surface LIMIT 2000";
        let mut stmt = con.prepare(&q).map_err(|e| e.to_string())?;
        let rows: Vec<Row> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                let text = |i: usize| -> rusqlite::Result<Option<String>> {
                    Ok(match r.get_ref(i)? {
                        rusqlite::types::ValueRef::Null => None,
                        v => Some(crate::text::str_of(&sql_value(v))),
                    })
                };
                Ok(Row {
                    id: r.get(0)?,
                    surface: text(1)?.unwrap_or_default(),
                    kind: text(2)?.unwrap_or_default(),
                    canonical: text(3)?,
                    status: text(4)?,
                    reason: text(5)?,
                    data: text(6)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let mut locs_stmt = con
            .prepare("SELECT role, path, line, note, rev, state, commit_sha, branch FROM location WHERE entity_id = ? LIMIT 20")
            .map_err(|e| e.to_string())?;
        let names = ["role", "path", "line", "note", "rev", "state", "commit_sha", "branch"];
        let mut refs = Vec::new();
        for row in rows {
            // (a location's columns, as the wire's free-form location has them)
            let locs: Vec<std::collections::BTreeMap<String, Value>> = locs_stmt
                .query_map([row.id], |r| {
                    names.iter().enumerate().map(|(i, n)| Ok(((*n).to_owned(), sql_value(r.get_ref(i)?)))).collect()
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?;
            let status = row.status.filter(|s| !s.is_empty()).unwrap_or_else(|| "pending".into());
            let canonical = row.canonical.filter(|c| !c.is_empty()).unwrap_or_else(|| row.surface.clone());
            let reason = row.reason.unwrap_or_default();
            // (Signal's data: any JSON object, by the schema)
            let data: Map<String, Value> = match row.data.filter(|d| !d.is_empty()) {
                Some(d) => match serde_json::from_str::<Value>(&d).map_err(|e| e.to_string())? {
                    Value::Object(o) => o,
                    _ => Map::new(),
                },
                None => Map::new(),
            };
            let locations: Vec<Value> = locs.iter().map(|l| json!(l)).collect();
            let said = summary(&row.kind, &status, &canonical, &reason, &Value::Object(data.clone()), &locations);
            refs.push(wire::SignalRef {
                surface: Some(row.surface),
                kind: Some(row.kind),
                canonical: Some(Some(canonical)),
                status: Some(status),
                summary: Some(Some(said)),
                reason: Some(reason),
                data: Some(data.into_iter().collect()),
                locations: Some(locs),
            });
        }
        Ok(refs)
    };
    Ok(match read() {
        Ok(refs) => answer(refs, None),
        Err(e) => answer(Vec::new(), Some(e)),
    })
}
