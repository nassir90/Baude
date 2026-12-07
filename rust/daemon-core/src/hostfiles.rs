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

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    gitread::{self, git as quiet_git},
    hostops::{Answer, Failure},
    server::Host,
    state::{expand, real, text, truthy},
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
    let pid = child.id() as i32;
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if done_rx.recv_timeout(Duration::from_secs(timeout)).is_err() {
            // SAFETY: kill(2) of our own child, not yet reaped (the waiter tells this thread first).
            unsafe { libc::kill(pid, libc::SIGKILL) };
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
fn real_of(path: &Value) -> Result<String, Failure> {
    match text(path).map(expand).filter(|p| p.is_absolute()) {
        Some(p) => Ok(real(&p).to_string_lossy().into_owned()),
        None => Err(Failure::value(say("host_errors.not_absolute"))),
    }
}

/// path made real, if it's in one of the server's sessions' folders (or, checkout, its own code's).
fn inside(host: &Host, path: &Value, checkout: bool) -> Result<String, Failure> {
    let real_path = real_of(path)?;
    let server = host.lock().unwrap();
    let within = server.sessions.values().any(|s| {
        text(&s.meta["cwd"])
            .is_some_and(|cwd| Path::new(&real_path).starts_with(real(Path::new(cwd))))
    });
    if within || checkout && real_path == real(&server.checkout).to_string_lossy() {
        return Ok(real_path);
    }
    Err(Failure::value(say("host_errors.not_in_session_folder")))
}

/// list_dir {path}: any folder's entries, folders first then by name (.git left out), each {name, dir, size?, ignored}.
pub(crate) fn list_dir(_host: &Host, msg: &Value) -> Answer {
    let path = msg["path"].clone();
    let real_path = real_of(&path)?;
    let mut entries: Vec<(String, PathBuf)> = match fs::read_dir(&real_path) {
        Ok(it) => it
            .filter_map(Result::ok)
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .filter(|(name, _)| name != ".git")
            .collect(),
        Err(e) => {
            let said = e.to_string();
            let said = said
                .split(" (os error ")
                .next()
                .unwrap_or_default()
                .to_owned();
            return Ok(json!({"path": path, "entries": [], "error": said}));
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
    .map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .split('\0')
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default();
    let mut out = Vec::new();
    for (name, p) in &entries {
        let dir = p.is_dir();
        let mut item = json!({"name": name, "dir": dir, "ignored": ignored.contains(name)});
        if !dir {
            match fs::metadata(p) {
                Ok(m) => item["size"] = json!(m.len()),
                Err(_) => continue,
            }
        }
        out.push(item);
    }
    Ok(json!({"path": path, "entries": out, "more": entries.len() == DIR_LIMIT}))
}

fn commits(text: &str) -> Vec<Value> {
    crate::text::splitlines(text)
        .into_iter()
        .filter_map(|line| {
            let p: Vec<&str> = line.split('\x1f').collect();
            (p.len() == 7).then(|| {
                json!({"sha": p[0], "parents": crate::text::words(p[1]), "author": p[2], "email": p[3],
                    "at": crate::text::parse_int(p[4]).unwrap_or(0),
                    "refs": p[5].split(',').map(str::trim).filter(|r| !r.is_empty()).collect::<Vec<_>>(),
                    "subject": p[6]})
            })
        })
        .collect()
}

fn ahead(cwd: &str, a: &str, b: &str) -> Option<(i64, i64)> {
    let out = git_text(
        cwd,
        &["rev-list", "--left-right", "--count", &format!("{a}...{b}")],
    )?;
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

fn pulls(host: &Host, msg: &Value) -> Answer {
    let cwd = inside(host, &msg["cwd"], false)?;
    let mut repo = text(&msg["repo"])
        .filter(|r| repo_re().is_match(r))
        .map(str::to_owned);
    if repo.is_none() {
        repo = git_text(&cwd, &["rev-parse", "--show-toplevel"])
            .filter(|t| !t.is_empty())
            .and_then(|top| gitread::github_repo(str::trim(&top)));
    }
    let Some(repo) = repo else {
        return Ok(json!({"what": "pulls", "repo": null, "prs": null, "gh": false}));
    };
    let fresh = truthy(&msg["fresh"]);
    let prs = gitread::pulls_read(&repo, fresh);
    let mut reply = json!({"what": "pulls", "repo": repo, "prs": prs,
        "gh": gitread::gh_path().is_some() && !gitread::pulls_signed_out()});
    let head = text(&msg["head"]).filter(|h| !h.starts_with('-') && !h.is_empty());
    if head.is_some() || truthy(&msg["people"]) {
        let signed = signed_in(fresh);
        reply["signed_in"] = json!(signed);
        if signed && let Some(head) = head {
            let found = gitread::gh_json(&[
                "pr",
                "list",
                "--repo",
                &repo,
                "--head",
                head,
                "--state",
                "all",
                "--limit",
                "1",
                "--json",
                "number,title,state,url",
            ]);
            if let Some(p) = found
                .as_ref()
                .and_then(Value::as_array)
                .and_then(|l| l.first())
                .filter(|p| p.is_object())
                && let Some(number) = p["number"]
                    .as_i64()
                    .or_else(|| p["number"].as_str().and_then(crate::text::parse_int))
            {
                reply["pr"] = json!({"number": number, "title": or_empty(&p["title"]),
                    "state": or_empty(&p["state"]).to_lowercase(), "url": or_empty(&p["url"]), "head": null});
            }
        }
        if signed && truthy(&msg["people"]) {
            reply["avatars"] = gitread::avatar_list(&repo);
        }
    }
    Ok(reply)
}

fn page(host: &Host, msg: &Value, cwd: &str) -> Answer {
    let transcript = {
        let server = host.lock().unwrap();
        text(&msg["session"])
            .and_then(|sid| server.sessions.get(sid))
            .and_then(|s| s.transcript(&server.dir))
    };
    let then = text(&msg["then"]).filter(|t| hex_re().is_match(t));
    let asked = msg["limit"].as_i64().unwrap_or(PAGE_STEP);
    let limit = ((asked.clamp(1, PAGE_LIMIT) + PAGE_STEP - 1) / PAGE_STEP * PAGE_STEP) as usize;
    let follow = msg.get("follow").is_none_or(truthy);
    let res = gitread::gather(
        cwd,
        transcript.as_deref(),
        gitread::valid_revs(&msg["revs"]).unwrap_or_default(),
        follow,
        truthy(&msg["every"]),
        then,
        truthy(&msg["fetch"]),
        limit,
    );
    if res["top"].is_null() {
        return Ok(json!({"what": "page", "folder": cwd, "error": say("host_errors.not_a_repo")}));
    }
    let repo = res["repo"].as_str().map(str::to_owned);
    let events: Vec<Value> = res["chat"]["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mine = res["mine"].clone();
    let mut heads: Vec<Value> = if mine.is_null() {
        vec![]
    } else {
        vec![mine.clone()]
    };
    for ev in &events {
        if matches!(ev["kind"].as_str(), Some("commit" | "push"))
            && truthy(&ev["branch"])
            && !heads.contains(&ev["branch"])
        {
            heads.push(ev["branch"].clone());
        }
    }
    let mut opened: Vec<i64> = Vec::new();
    for ev in &events {
        if ev["kind"] != "pr" {
            continue;
        }
        if let Some(m) = gitread::chat_pr_url().captures(ev["url"].as_str().unwrap_or_default())
            && repo
                .as_ref()
                .is_some_and(|r| m[1].to_lowercase() == r.to_lowercase())
            && let Some(n) = crate::text::parse_int(&m[2])
            && !opened.contains(&n)
        {
            opened.push(n);
        }
    }
    let prs = repo.as_deref().and_then(gitread::pulls_states);
    let branches: Vec<Value> = res["branches"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            let mut b = b.clone();
            b["remote"] = json!(truthy(&b["remote"]));
            b["touched"] = json!(truthy(&b["touched"]));
            b
        })
        .collect();
    let commits = res["commits"].as_array().cloned().unwrap_or_default();
    let made: Vec<Value> = events
        .iter()
        .filter(|e| e["kind"] == "commit")
        .map(|e| json!({"sha": e["sha"], "subject": e["subject"], "tool_use_id": e["tool_use_id"], "branch": e["branch"]}))
        .collect();
    let links: Vec<Value> = transcript
        .as_deref()
        .map(gitread::chat_pr_links)
        .unwrap_or_default()
        .into_iter()
        .map(|(r, n)| json!({"repo": r, "number": n}))
        .collect();
    let set = |v: &Value| -> Value { if v.is_null() { json!([]) } else { v.clone() } };
    let revs: Vec<Value> = res["revs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| !r.as_str().unwrap_or_default().starts_with("--"))
        .cloned()
        .collect();
    Ok(
        json!({"what": "page", "top": res["top"], "folder": cwd, "branches": branches, "picked": res["picked"],
        "rev": res["rev"], "mine": mine, "branch": res["branch"], "parent": res["parent"], "commits": commits,
        "own": set(&res["own"]), "theirs": set(&res["theirs"]), "revs": revs, "repo": res["repo"],
        "every": res["every"], "fetched": res["fetched"], "found": res["found"], "more": commits.len() >= limit,
        "made": made, "heads": heads, "opened": opened, "links": links, "prs": prs}),
    )
}

fn card_github(top: &str, sha: &str) -> Answer {
    let mut reply = json!({"what": "card", "sha": sha});
    let Some(repo) = gitread::github_repo(top) else {
        return Ok(reply);
    };
    if !hex_re().is_match(sha) || !signed_in(false) {
        return Ok(reply);
    }
    let on_github = gitread::gh_json(&["api", &format!("repos/{repo}/commits/{sha}")]);
    if let Some(login) = on_github
        .as_ref()
        .filter(|v| v.is_object())
        .map(|v| &v["author"]["login"])
        .filter(|l| truthy(l))
    {
        reply["login"] = login.clone();
    }
    let found = gitread::gh_json(&["api", &format!("repos/{repo}/commits/{sha}/pulls")]);
    reply["prs"] = match found.as_ref().and_then(Value::as_array) {
        Some(list) => json!(list
            .iter()
            .take(CARD_PRS)
            .filter(|p| p.is_object())
            .map(|p| {
                let state = if truthy(&p["merged_at"]) { json!("merged") } else { p.get("state").cloned().unwrap_or(json!("")) };
                let url = if truthy(&p["html_url"]) { p["html_url"].clone() } else { json!("") };
                json!({"number": p.get("number").cloned().unwrap_or(Value::Null),
                    "title": p.get("title").cloned().unwrap_or(json!("")), "state": state, "url": url, "head": null})
            })
            .collect::<Vec<_>>()),
        None => json!([]),
    };
    Ok(reply)
}

fn card(top: &str, sha: &str) -> Answer {
    let Some(d) = gitread::git_commit_card(top, sha) else {
        return Ok(
            json!({"what": "card", "error": wording::say("git.no_commit", &[("sha", json!(sha))])}),
        );
    };
    let full = d["sha"].as_str().unwrap_or_default().to_owned();
    let refs = host_git(
        top,
        &[
            "for-each-ref",
            "--contains",
            &full,
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
        20,
        20_000,
    )
    .unwrap_or_default();
    let refs = crate::text::words(&refs);
    let remotes: Vec<&str> = refs
        .iter()
        .filter(|r| r.starts_with("refs/remotes/") && !r.ends_with("/HEAD"))
        .map(|r| r.trim_start_matches("refs/remotes/"))
        .collect();
    let files = d["files"].as_array().cloned().unwrap_or_default();
    let mut reply = json!({"what": "card", "sha": full, "parents": d["parents"], "author": d["author"],
        "email": d["email"], "at": d["at"], "ct": d["ct"], "committer": d["committer"], "message": d["message"],
        "files": files.iter().take(FILES_LIMIT).cloned().collect::<Vec<_>>(), "more_files": files.len() > FILES_LIMIT,
        "on": refs.iter().filter_map(|r| r.strip_prefix("refs/heads/")).collect::<Vec<_>>(),
        "remotes": remotes, "login": d["login"]});
    if let Some(repo) = gitread::github_repo(top)
        && !remotes.is_empty()
    {
        reply["url"] = json!(format!("https://github.com/{repo}/commit/{full}"));
    }
    Ok(reply)
}

/// int(msg.get(key) or default), as Python takes it.
fn int_field(value: &Value, default: i64) -> Result<i64, Failure> {
    if !truthy(value) {
        return Ok(default);
    }
    match value {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| Failure::value("number")),
        Value::Bool(b) => Ok(*b as i64),
        Value::String(s) => crate::text::parse_int(s).ok_or_else(|| {
            Failure::value(format!(
                "invalid literal for int() with base 10: {}",
                crate::procs::py_repr(s)
            ))
        }),
        _ => Err(Failure::Typed(
            "TypeError",
            "int() argument must be a string, a bytes-like object or a real number".into(),
        )),
    }
}

/// git {cwd, what, ...}: log, card, diff, page or pulls.
pub(crate) fn git(host: &Host, msg: &Value) -> Answer {
    let what = msg["what"].clone();
    if what == "pulls" {
        return pulls(host, msg);
    }
    let cwd = inside(host, &msg["cwd"], what == "log")?;
    if let Some(missing) = crate::deps::missing("git") {
        let mut out = json!({"what": what});
        if what == "page" {
            out["folder"] = json!(cwd);
        }
        out["missing"] = missing;
        return Ok(out);
    }
    if what == "page" {
        return page(host, msg, &cwd);
    }
    let Ok(top) = host_git(&cwd, &["rev-parse", "--show-toplevel"], 20, OUT_LIMIT) else {
        return Ok(json!({"what": what, "error": say("host_errors.not_a_repo")}));
    };
    let top = str::trim(&top).to_owned();
    if what == "log" {
        let limit = int_field(&msg["limit"], 50)?.clamp(1, LOG_LIMIT);
        let skip = int_field(&msg["skip"], 0)?.max(0);
        let revs = gitread::valid_revs(&msg["revs"]);
        if revs.is_some() || truthy(&msg["every"]) {
            let revs = if truthy(&msg["every"]) {
                vec!["--branches".into(), "--remotes".into(), "--tags".into()]
            } else {
                revs.unwrap_or_default()
            };
            let commits = gitread::git_log(
                &top,
                &revs,
                limit as usize,
                skip as usize,
                truthy(&msg["first_parent"]),
            );
            let more = commits.len() as i64 >= limit;
            return Ok(
                json!({"what": what, "top": top, "commits": commits, "skip": skip, "more": more}),
            );
        }
        let rev = text(&msg["rev"])
            .filter(|r| !r.starts_with('-'))
            .unwrap_or("HEAD");
        let (n, skipped) = (limit.to_string(), skip.to_string());
        let log = host_git(
            &cwd,
            &[
                "log",
                &format!("--format={FIELDS}"),
                "-n",
                &n,
                "--skip",
                &skipped,
                rev,
                "--",
            ],
            20,
            OUT_LIMIT,
        );
        let log = match log {
            Ok(log) => log,
            Err(err) => return Ok(json!({"what": what, "error": err})),
        };
        let name =
            str::trim(&git_text(&cwd, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default())
                .to_owned();
        let upstream = str::trim(
            &git_text(&cwd, &["rev-parse", "--abbrev-ref", "@{upstream}"]).unwrap_or_default(),
        )
        .to_owned();
        let mut branch = json!({"name": if name.is_empty() { Value::Null } else { json!(name) },
            "upstream": if upstream.is_empty() { Value::Null } else { json!(upstream) }});
        if !upstream.is_empty()
            && let Some((a, b)) = ahead(&cwd, "HEAD", "@{upstream}")
        {
            branch["ahead"] = json!(a);
            branch["behind"] = json!(b);
        }
        let more = log.matches('\n').count() as i64 >= limit;
        return Ok(
            json!({"what": what, "top": top, "branch": branch, "commits": commits(&log), "skip": skip, "more": more}),
        );
    }
    let Some(sha) = text(&msg["sha"]).filter(|s| !s.is_empty() && !s.starts_with('-')) else {
        return Ok(json!({"what": what, "error": "a commit's sha, please"}));
    };
    if what == "card" {
        return if truthy(&msg["github"]) {
            card_github(&top, sha)
        } else {
            card(&top, sha)
        };
    }
    if what == "diff" {
        let path = text(&msg["path"]);
        let mut args = vec!["show", "--format=", sha, "--"];
        args.extend(path.filter(|p| !p.is_empty()));
        let diff = match host_git(&cwd, &args, 20, DIFF_LIMIT + 1) {
            Ok(diff) => diff,
            Err(err) => return Ok(json!({"what": what, "error": err})),
        };
        let truncated = diff.chars().count() > DIFF_LIMIT;
        let shown: String = diff.chars().take(DIFF_LIMIT).collect();
        return Ok(
            json!({"what": what, "sha": sha, "path": path, "text": shown, "truncated": truncated}),
        );
    }
    Ok(json!({"what": what, "error": "git takes log, card, diff, page or pulls"}))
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
        let n = json!(locations.len());
        if truthy(&d["pick"]) {
            return wording::say(
                "lookup.matches_pick",
                &[
                    ("n", n),
                    ("pick", d["pick"].clone()),
                    ("why", json!(reason)),
                ],
            );
        }
        return wording::say("lookup.matches", &[("n", n), ("why", json!(reason))]);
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
            return wording::say("lookup.env_var_counts", &[("counts", json!(counts))]);
        }
        "tool" => {
            let n = d["input"].as_array().map_or(0, Vec::len);
            let name = if truthy(&d["tool"]) {
                crate::text::str_of(&d["tool"])
            } else {
                canonical.to_owned()
            };
            let head = if truthy(&d["input"]) {
                wording::say(
                    "lookup.tool_inputs",
                    &[("name", json!(name)), ("n", json!(n))],
                )
            } else {
                wording::say("lookup.tool_named", &[("name", json!(name))])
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
                path.rsplit('/').next().unwrap_or_default().to_owned()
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
            return wording::say(
                "lookup.located_on",
                &[
                    ("role", json!(role)),
                    ("where", json!(where_)),
                    ("rev", loc["rev"].clone()),
                ],
            );
        }
        return wording::say(
            "lookup.located",
            &[("role", json!(role)), ("where", json!(where_))],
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

/// signal_names {cwd, session?}: the names Signal's glossary has for the folder, read as they are.
pub(crate) fn signal_names(host: &Host, msg: &Value) -> Answer {
    let cwd = inside(host, &msg["cwd"], false)?;
    let place = signal_place(&cwd);
    let db = place.store.join("signal.db");
    let root = place.top.clone().unwrap_or_else(|| cwd.clone());
    if !db.exists() {
        return Ok(json!({"glossary": null, "root": root, "refs": []}));
    }
    let glossary = db.to_string_lossy().into_owned();
    let failed = |e: String| json!({"glossary": glossary, "root": root, "refs": [], "error": e});
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    let con = match rusqlite::Connection::open_with_flags(format!("file:{glossary}?mode=ro"), flags)
    {
        Ok(con) => con,
        Err(e) => return Ok(failed(e.to_string())),
    };
    let _ = con.busy_timeout(Duration::from_secs(5));
    let read = || -> Result<Vec<Value>, String> {
        let mut q = "SELECT e.id, a.surface, e.kind, e.canonical, e.status, e.reason, e.data FROM alias a JOIN entity e \
                     ON e.id = a.entity_id WHERE a.checkout = ? AND a.scope = ?"
            .to_owned();
        let mut args: Vec<String> = vec![place.checkout.clone(), place.scope.clone()];
        let sessions: Vec<String> = [&msg["session"], &msg["cli_id"]]
            .iter()
            .filter_map(|s| text(s))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if !sessions.is_empty() {
            let marks = vec!["?"; sessions.len()].join(",");
            q +=
                &format!(" AND e.id IN (SELECT entity_id FROM mention WHERE session IN ({marks}))");
            args.extend(sessions);
        }
        q += " ORDER BY e.kind, a.surface LIMIT 2000";
        let mut stmt = con.prepare(&q).map_err(|e| e.to_string())?;
        let rows: Vec<Vec<Value>> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                (0..7).map(|i| r.get_ref(i).map(sql_value)).collect()
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let mut locs_stmt = con
            .prepare("SELECT role, path, line, note, rev, state, commit_sha, branch FROM location WHERE entity_id = ? LIMIT 20")
            .map_err(|e| e.to_string())?;
        let names = [
            "role",
            "path",
            "line",
            "note",
            "rev",
            "state",
            "commit_sha",
            "branch",
        ];
        let mut refs = Vec::new();
        for row in rows {
            let locs: Vec<Value> = locs_stmt
                .query_map([row[0].as_i64()], |r| {
                    let mut m = Map::new();
                    for (i, n) in names.iter().enumerate() {
                        m.insert((*n).into(), r.get_ref(i).map(sql_value)?);
                    }
                    Ok(Value::Object(m))
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?;
            let (surface, kind) = (row[1].clone(), crate::text::str_of(&row[2]));
            let status = if truthy(&row[4]) {
                crate::text::str_of(&row[4])
            } else {
                "pending".into()
            };
            let canonical = if truthy(&row[3]) {
                row[3].clone()
            } else {
                surface.clone()
            };
            let reason = or_empty(&row[5]);
            let data = match &row[6] {
                Value::String(s) if !s.is_empty() => {
                    let parsed: Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
                    if truthy(&parsed) { parsed } else { json!({}) }
                }
                _ => json!({}),
            };
            let said = summary(
                &kind,
                &status,
                &crate::text::str_of(&canonical),
                &reason,
                &data,
                &locs,
            );
            refs.push(
                json!({"surface": surface, "kind": row[2], "canonical": canonical, "status": status,
                "summary": said, "reason": reason, "data": data, "locations": locs}),
            );
        }
        Ok(refs)
    };
    Ok(match read() {
        Ok(refs) => json!({"glossary": glossary, "root": root, "refs": refs}),
        Err(e) => failed(e),
    })
}
