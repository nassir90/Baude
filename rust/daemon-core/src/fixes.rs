//! Feedback and its fixes, as the host does them for a head with no gh of its own (a phone's): a note filed as an
//! issue (Python's ServerRunning.feedback), and Ongoing Feedback read and acted on (hostfixes.py, with the parts of
//! the app's fixes.py it uses): the issues and where each stands (list), a fix's image (shot), and what's done
//! (merge, discard, reopen, reply, fix, stop). A fix's round is a process of its own, the app's own `fixes.py fix N`,
//! started here as Python starts it. Everything that runs gh or git runs off the host's lock.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::{
    server::{Host, error, reply},
    state::{now, read_json, text, truthy, xdg},
    wording::say,
};

const PRIVATE_FEEDBACK: &[(&str, &str)] = &[("nassir90/Baude", "nassir90/BaudeInternal")];
const ISSUE_FIELDS: &str =
    "number,title,body,state,stateReason,author,createdAt,updatedAt,url,comments";
const PR_FIELDS: &str = "number,title,state,isDraft,headRefName,headRefOid,isCrossRepository,url,mergedAt,updatedAt,closingIssuesReferences";
const TRUSTED: &[&str] = &["OWNER", "MEMBER", "COLLABORATOR"];
const LIST_LIMIT: &str = "100";
const STALE_S: f64 = (45 * 60 + 5 * 60) as f64;
const ONGOING: &[&str] = &["ready", "working", "open", "filed", "saved"];
const HEADINGS: &[(&str, &str)] = &[
    ("working", "in progress"),
    ("ready", "ready for review"),
    ("failed", "failed"),
    ("stopped", "stopped"),
    ("nochange", "no change"),
    ("discarded", "fix discarded"),
];
const SHOTS_BRANCH: &str = "fix-shots";
const TEXT_END: &str = "<!-- /baude-fix -->";
const GH_CHECKED: Duration = Duration::from_secs(60);

static PRIVATE_SEEN: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
static CAN_WRITE: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
static SEEN: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
static FILING: Mutex<Option<BTreeMap<String, Value>>> = Mutex::new(None);

/// The checkout fixes are made from (BAUDE_FIX_ROOT: a test's clone), and the one fixes.py is in.
#[derive(Clone)]
pub(crate) struct Where {
    root: PathBuf,
    here: PathBuf,
}

impl Where {
    pub fn of(checkout: &Path) -> Self {
        let root = std::env::var_os("BAUDE_FIX_ROOT")
            .map_or_else(|| checkout.to_path_buf(), PathBuf::from);
        Self {
            root,
            here: checkout.to_path_buf(),
        }
    }
}

fn data_dir(parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(xdg("XDG_DATA_HOME", ".local/share"), |p, part| p.join(part))
}

fn fixes_home() -> PathBuf {
    data_dir(&["baude", "fixes"])
}

pub(crate) fn gh_path() -> Option<PathBuf> {
    if let Some(gh) = std::env::var_os("BAUDE_GH") {
        return (!gh.is_empty()).then(|| PathBuf::from(gh));
    }
    crate::agent::executable(Path::new("gh")).or_else(|| {
        ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"]
            .iter()
            .map(PathBuf::from)
            .find(|p| crate::agent::executable(p).is_some())
    })
}

/// gh's Dep (deps.info's), as it's said with an error for want of it.
pub(crate) fn gh_dep() -> Value {
    let fix = gh_fix();
    json!({"dep": "gh", "name": "GitHub CLI", "where": "host", "present": false, "fix": fix.is_empty().then_some(None).unwrap_or(Some(fix)),
           "link": "https://cli.github.com", "group": "deps.git_github", "check": false, "ready": null})
}

/// The command that installs gh here (schema/deps/gh.json's), or "" where there's none.
fn gh_fix() -> &'static str {
    if cfg!(target_os = "macos") {
        return "brew install gh";
    }
    let release = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let id = release
        .lines()
        .find_map(|l| l.strip_prefix("ID="))
        .unwrap_or_default()
        .trim_matches('"')
        .to_owned();
    match id.as_str() {
        "fedora" | "rhel" | "centos" => "sudo dnf install gh",
        "arch" | "manjaro" | "endeavouros" => "sudo pacman -S github-cli",
        "debian" | "ubuntu" | "linuxmint" | "pop" => "sudo apt install gh",
        _ => "",
    }
}

/// What's said with no gh for feature (deps.say's words for it; the deps port, #603/#604, will say it in one place).
pub(crate) fn gh_missing(feature: &str) -> String {
    let name = say(feature, &[]).trim_end_matches('…').to_owned();
    let fix = gh_fix();
    if fix.is_empty() {
        return say(
            "deps.needs_link",
            &[
                ("feature", json!(name)),
                ("dep", json!("GitHub CLI")),
                ("link", json!("https://cli.github.com")),
            ],
        );
    }
    say(
        "deps.needs_fix",
        &[
            ("feature", json!(name)),
            ("dep", json!("GitHub CLI")),
            ("fix", json!(fix)),
        ],
    )
}

/// gh, given body on its stdin: (it worked, what it printed or its error).
fn gh(args: &[&str], body: Option<&str>, timeout: u64, feature: &str) -> (bool, String) {
    let Some(exe) = gh_path() else {
        return (false, gh_missing(feature));
    };
    let mut child = match Command::new(exe)
        .args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => return (false, e.to_string()),
    };
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(body.unwrap_or_default().as_bytes());
    }
    let out = match wait_output(child, Duration::from_secs(timeout)) {
        Ok(out) => out,
        Err(e) => return (false, e),
    };
    let ok = out.status.success();
    let said = if ok || out.stderr.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    };
    (
        ok,
        baude_wire::py::strip(&String::from_utf8_lossy(said)).to_owned(),
    )
}

/// The child's output, or the error Python's subprocess.run gives once its timeout's past (the child killed).
pub(crate) fn wait_output(
    mut child: std::process::Child,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    use std::io::Read;
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(out) = out.as_mut() {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(err) = err.as_mut() {
            let _ = err.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "Command '{:?}' timed out after {} seconds",
                    "gh",
                    timeout.as_secs()
                ));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok(std::process::Output {
        status,
        stdout: reader.join().unwrap_or_default(),
        stderr: err_reader.join().unwrap_or_default(),
    })
}

fn must_gh(args: &[&str], body: Option<&str>, timeout: u64) -> Result<String, String> {
    let (ok, out) = gh(args, body, timeout, "window.ongoing_feedback");
    if ok {
        Ok(out)
    } else if out.is_empty() {
        Err(format!(
            "gh {} {} failed",
            args[0],
            args.get(1).unwrap_or(&"")
        ))
    } else {
        Err(out)
    }
}

fn git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// owner/name of the GitHub repository root's checkout came from, or None.
fn code_repo(root: &Path) -> Option<String> {
    let url = git(root, &["config", "--get", "remote.origin.url"])?;
    let url = String::from_utf8_lossy(&url).trim().to_owned();
    let at = url.find("github.com")? + "github.com".len();
    let rest = url[at..].strip_prefix([':', '/'])?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

/// Where new feedback's filed: the private repository the checkout's has if gh shows it, else the checkout's own.
fn submit_issue_target(root: &Path) -> Option<String> {
    let code = code_repo(root)?;
    let Some(&(_, private)) = PRIVATE_FEEDBACK.iter().find(|(c, _)| *c == code) else {
        return Some(code);
    };
    let seen = PRIVATE_SEEN.lock().unwrap().get(private).copied();
    let seen = match seen {
        Some(seen) => seen,
        None => {
            let (ok, out) = gh(
                &["repo", "view", private, "--json", "name"],
                None,
                20,
                "window.ongoing_feedback",
            );
            if !ok && !out.contains("Could not resolve to a Repository") {
                return None;
            }
            PRIVATE_SEEN.lock().unwrap().insert(private.to_owned(), ok);
            ok
        }
    };
    Some(if seen { private.to_owned() } else { code })
}

fn issue_locations(target: &str, code: &str) -> Vec<String> {
    let mut out = vec![target.to_owned()];
    if code != target && !code.is_empty() {
        out.push(code.to_owned());
    }
    out.retain(|r| !r.is_empty());
    out
}

fn key_of(repo: &str, number: &Value, code: &str) -> Value {
    if repo == code {
        number.clone()
    } else {
        json!(format!(
            "{}-{}",
            repo.split_once('/').map_or(repo, |(_, n)| n),
            baude_wire::py::py_str(number)
        ))
    }
}

fn is_key(text: &str) -> bool {
    text.chars().all(|c| c.is_ascii_digit()) && !text.is_empty()
        || text.rsplit_once('-').is_some_and(|(name, n)| {
            !n.is_empty()
                && n.chars().all(|c| c.is_ascii_digit())
                && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        })
}

fn parse_key(value: &Value) -> Result<Value, String> {
    let text = baude_wire::py::py_str(value);
    if !is_key(&text) {
        return Err(format!("not a fix: {text}"));
    }
    Ok(if text.chars().all(|c| c.is_ascii_digit()) {
        json!(text.parse::<i64>().unwrap_or(0))
    } else {
        json!(text)
    })
}

fn fix_key(item: &Value) -> Value {
    item.get("key")
        .cloned()
        .unwrap_or_else(|| item["number"].clone())
}

fn fix_dir(key: &Value) -> PathBuf {
    fixes_home().join(baude_wire::py::py_str(key))
}

fn machine() -> String {
    let host = crate::state::hostname();
    host.split('.').next().unwrap_or_default().trim().to_owned()
}

fn read_state(key: &Value) -> Value {
    read_json(&fix_dir(key).join("fix.json"))
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_state(key: &Value, changes: Value) -> Result<(), String> {
    let mut state = read_state(key);
    for (k, v) in changes.as_object().into_iter().flatten() {
        state[k] = v.clone();
    }
    let path = fix_dir(key).join("fix.json");
    crate::atomic::write_json(
        &path,
        &state,
        None,
        crate::atomic::Options {
            mode: None,
            strict: true,
        },
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// A round's process is running on this machine.
fn running_here(key: &Value) -> bool {
    let Some(pid) = read_state(key)["pid"].as_i64().filter(|p| *p != 0) else {
        return false;
    };
    crate::state::output("ps", &["-p", &pid.to_string(), "-o", "command="])
        .is_some_and(|out| out.contains("fixes.py"))
}

fn epoch(iso: &Value) -> f64 {
    crate::search::ref_epoch(iso).unwrap_or(0.0)
}

fn parse_mark(body: &str) -> Option<Value> {
    let start = body.find("<!-- baude-fix {")? + "<!-- baude-fix ".len();
    let end = start + body[start..].find("} -->")? + 1;
    let mut mark: Value = serde_json::from_str(&body[start..end]).ok()?;
    if !mark.is_object()
        || !mark["round"].is_i64()
        || !mark["state"]
            .as_str()
            .is_some_and(|st| HEADINGS.iter().any(|(k, _)| *k == st))
    {
        return None;
    }
    let shots: Vec<Value> = mark["shots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s.is_object())
        .map(|s| {
            let side = |k: &str| {
                if shot_path_ok(&s[k]) {
                    s[k].clone()
                } else {
                    Value::Null
                }
            };
            let label = if truthy(&s["label"]) {
                baude_wire::py::py_str(&s["label"])
            } else {
                String::new()
            };
            json!({"label": label, "before": side("before"), "after": side("after")})
        })
        .collect();
    mark["shots"] = json!(shots);
    Some(mark)
}

fn shot_path_ok(path: &Value) -> bool {
    let Some(path) = path.as_str() else {
        return false;
    };
    let parts: Vec<&str> = path.split('/').collect();
    parts.len() == 3
        && is_key(parts[0])
        && !parts[1].is_empty()
        && parts[1].chars().all(|c| c.is_ascii_digit())
        && parts[2].strip_suffix(".png").is_some_and(|n| {
            !n.is_empty()
                && n.chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        })
}

fn comment_text(body: &str) -> String {
    let Some(start) = body.find("<!-- baude-fix {") else {
        return baude_wire::py::strip(body).to_owned();
    };
    let end = body[start..]
        .find(" -->")
        .map_or(body.len(), |e| start + e + 4);
    let rest = format!("{}{}", &body[..start], &body[end..]);
    let rest = rest.split(TEXT_END).next().unwrap_or_default();
    let rest = baude_wire::py::strip(rest);
    let rest = if rest.starts_with("### ") {
        rest.split_once('\n').map_or("", |(_, r)| r)
    } else {
        rest
    };
    baude_wire::py::strip(rest).to_owned()
}

fn round_body(repo: &str, state: &str, round: i64, machine: &str) -> String {
    let mark = json!({"state": state, "round": round, "machine": machine});
    let line = format!(
        "<!-- baude-fix {} -->",
        baude_wire::py::dumps_unicode(&mark).replace("--", "-\\u002d")
    );
    let heading = HEADINGS
        .iter()
        .find(|(k, _)| *k == state)
        .map_or(state, |(_, h)| h);
    let _ = repo;
    format!(
        "{line}\n### {}\n\n\n\n{TEXT_END}",
        baude_wire::py::capitalize(heading)
    )
    .trim()
    .to_owned()
        + "\n"
}

fn pr_of(key: &Value, prs: &[Value]) -> Option<Value> {
    let branch = format!("fix/{}", baude_wire::py::py_str(key));
    let rank = |p: &Value| match p["state"].as_str() {
        Some("OPEN") => 2,
        Some("MERGED") => 1,
        _ => 0,
    };
    let mut best: Option<&Value> = None;
    for p in prs.iter().filter(|p| {
        p["headRefName"] == json!(branch) && !truthy(&p["isCrossRepository"])
            || p["closingIssuesReferences"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|i| i["number"] == *key)
    }) {
        let better = best
            .is_none_or(|b| (rank(p), epoch(&p["updatedAt"])) > (rank(b), epoch(&b["updatedAt"])));
        if better {
            best = Some(p);
        }
    }
    best.cloned()
}

fn status_of(issue: &Value, pr: Option<&Value>, working: bool) -> &'static str {
    let reason = issue["stateReason"]
        .as_str()
        .unwrap_or_default()
        .to_uppercase();
    let merged = pr.is_some_and(|p| truthy(&p["mergedAt"])) && reason != "REOPENED";
    if issue["state"] == "CLOSED" {
        return if reason == "NOT_PLANNED" {
            "rejected"
        } else if merged {
            "merged"
        } else {
            "closed"
        };
    }
    if merged {
        return "merged";
    }
    if working {
        return "working";
    }
    match pr {
        Some(p) if p["state"] == "OPEN" => {
            if truthy(&p["isDraft"]) {
                "working"
            } else {
                "ready"
            }
        }
        _ => "open",
    }
}

fn item_of(issue: &Value, prs: &[Value], key: Value, location: &str) -> Value {
    let at_now = now();
    let mut thread = Vec::new();
    for c in issue["comments"].as_array().into_iter().flatten() {
        let trusted = c["authorAssociation"]
            .as_str()
            .is_some_and(|a| TRUSTED.contains(&a));
        let body = c["body"].as_str().unwrap_or_default();
        thread.push(json!({"author": text(&c["author"]["login"]).unwrap_or_default(), "at": baude_wire::py::float(epoch(&c["createdAt"])),
                           "text": comment_text(body), "mark": if trusted { parse_mark(body) } else { None },
                           "trusted": trusted}));
    }
    let marks: Vec<&Value> = thread.iter().filter(|e| truthy(&e["mark"])).collect();
    let rounds = marks
        .iter()
        .filter_map(|e| e["mark"]["round"].as_i64())
        .max()
        .unwrap_or(0);
    let here = running_here(&key);
    let me = machine();
    let mut going: Vec<(Value, i64, &Value)> = Vec::new();
    for e in &marks {
        let mark = &e["mark"];
        let id = (mark["machine"].clone(), mark["round"].as_i64().unwrap_or(0));
        going.retain(|g| (g.0.clone(), g.1) != id);
        if mark["state"] == "working" {
            going.push((id.0, id.1, e));
        }
    }
    let going: Vec<&(Value, i64, &Value)> = going
        .iter()
        .filter(|g| at_now - g.2["at"].as_f64().unwrap_or(0.0) < STALE_S)
        .filter(|g| here || g.0 != json!(me))
        .collect();
    let working = if let Some(last) = going.last() {
        json!({"machine": text(&last.0).unwrap_or_default(), "round": last.1, "at": last.2["at"]})
    } else if here {
        json!({"machine": me, "round": rounds + 1, "at": baude_wire::py::float(at_now)})
    } else {
        Value::Null
    };
    let pr = pr_of(&key, prs);
    let status = status_of(issue, pr.as_ref(), !working.is_null());
    let error_now = read_state(&key)["error"].clone();
    json!({"number": issue["number"], "key": key, "issue_location": location,
           "title": text(&issue["title"]).unwrap_or_default(),
           "body": baude_wire::py::strip(issue["body"].as_str().unwrap_or_default()),
           "author": text(&issue["author"]["login"]).unwrap_or_default(), "url": text(&issue["url"]).unwrap_or_default(),
           "created": baude_wire::py::float(epoch(&issue["createdAt"])), "updated": baude_wire::py::float(epoch(&issue["updatedAt"])),
           "status": status, "thread": thread, "rounds": rounds, "working": working, "here": here, "error": error_now,
           "pr": pr.map(|p| json!({"number": p["number"], "url": text(&p["url"]).unwrap_or_default(),
                                   "state": text(&p["state"]).unwrap_or_default(), "head": text(&p["headRefName"]).unwrap_or_default(),
                                   "sha": text(&p["headRefOid"]).unwrap_or_default(), "cross": truthy(&p["isCrossRepository"])}))})
}

fn can_write(repo: &str) -> bool {
    if let Some(&known) = CAN_WRITE.lock().unwrap().get(repo) {
        return known;
    }
    let (ok, out) = gh(
        &[
            "repo",
            "view",
            repo,
            "--json",
            "viewerPermission",
            "--jq",
            ".viewerPermission",
        ],
        None,
        20,
        "window.ongoing_feedback",
    );
    if !ok {
        return false;
    }
    let yes = matches!(
        out.trim().to_uppercase().as_str(),
        "ADMIN" | "MAINTAIN" | "WRITE"
    );
    CAN_WRITE.lock().unwrap().insert(repo.to_owned(), yes);
    yes
}

fn load(w: &Where, target: &str) -> Result<Value, String> {
    let code = code_repo(&w.root).unwrap_or_else(|| target.to_owned());
    let locations = issue_locations(target, &code);
    let parse = |out: String| {
        serde_json::from_str::<Value>(if out.is_empty() { "[]" } else { &out })
            .map_err(|e| e.to_string())
    };
    let prs = parse(must_gh(
        &[
            "pr", "list", "--repo", &code, "--state", "all", "--limit", LIST_LIMIT, "--json",
            PR_FIELDS,
        ],
        None,
        60,
    )?)?;
    let prs = prs.as_array().cloned().unwrap_or_default();
    let mut items = Vec::new();
    for location in &locations {
        let issues = parse(must_gh(
            &[
                "issue",
                "list",
                "--repo",
                location,
                "--state",
                "all",
                "--limit",
                LIST_LIMIT,
                "--json",
                ISSUE_FIELDS,
            ],
            None,
            60,
        )?)?;
        for i in issues.as_array().into_iter().flatten() {
            items.push(item_of(
                i,
                &prs,
                key_of(location, &i["number"], &code),
                location,
            ));
        }
    }
    items.sort_by(|a, b| {
        let key = |i: &Value| {
            let s = i["status"].as_str().unwrap_or_default();
            (
                ONGOING
                    .iter()
                    .position(|o| *o == s)
                    .unwrap_or(ONGOING.len()),
                -i["updated"].as_f64().unwrap_or(0.0),
            )
        };
        let (ka, kb) = (key(a), key(b));
        ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1))
    });
    let writes = locations.iter().all(|r| can_write(r));
    Ok(json!({"items": items, "can_write": writes, "locations": locations}))
}

fn save_list(repo: &str, data: &Value) {
    let mut kept = data.clone();
    kept["repo"] = json!(repo);
    kept["read"] = baude_wire::py::float(now());
    let _ = fs::create_dir_all(fixes_home());
    let _ = crate::atomic::write_json(
        &fixes_home().join("issues.json"),
        &kept,
        None,
        crate::atomic::Options::default(),
    );
}

fn location_of(item: &Value, repo: &str) -> String {
    text(&item["issue_location"]).unwrap_or(repo).to_owned()
}

fn remove_worktree(w: &Where, key: &Value) {
    let src = fix_dir(key).join("src");
    let src_s = src.to_string_lossy().into_owned();
    let _ = git(&w.root, &["worktree", "remove", "--force", &src_s]);
    let _ = fs::remove_dir_all(&src);
    let _ = git(&w.root, &["worktree", "prune"]);
}

fn start_fix(w: &Where, key: &Value, reply_text: Option<&str>) -> Result<(), String> {
    if running_here(key) {
        return Ok(());
    }
    let dir = fix_dir(key);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("log"))
        .map_err(|e| e.to_string())?;
    let mut command =
        Command::new(std::env::var_os("BAUDE_PYTHON").unwrap_or_else(|| "python3".into()));
    command
        .arg(w.here.join("fixes.py"))
        .arg("fix")
        .arg(baude_wire::py::py_str(key))
        .current_dir(&w.here)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    if let Some(text) = reply_text {
        command.arg(format!("--reply={text}"));
    }
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let child = command.spawn().map_err(|e| e.to_string())?;
    write_state(key, json!({"pid": child.id(), "error": null}))?;
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(())
}

fn stop(key: &Value) {
    if let Some(pid) = read_state(key)["pid"].as_i64().filter(|p| *p != 0)
        && running_here(key)
    {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
}

fn shot_bytes(w: &Where, path: &Value) -> Option<Vec<u8>> {
    if !shot_path_ok(path) {
        return None;
    }
    let path = path.as_str()?;
    let kept = fixes_home().join("shots").join(path);
    if let Ok(data) = fs::read(&kept) {
        return Some(data);
    }
    let spec = format!("origin/{SHOTS_BRANCH}:{path}");
    let data = git(&w.root, &["show", &spec]).or_else(|| {
        let refspec = format!("+refs/heads/{SHOTS_BRANCH}:refs/remotes/origin/{SHOTS_BRANCH}");
        git(&w.root, &["fetch", "--quiet", "origin", &refspec]);
        git(&w.root, &["show", &spec])
    })?;
    if data.is_empty() {
        return None;
    }
    if let Some(parent) = kept.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&kept, &data);
    Some(data)
}

/// Where feedback is read from, if gh's there and signed in; asked of GitHub at most once a minute.
fn repo(w: &Where) -> Option<String> {
    let mut seen = SEEN.lock().unwrap();
    if let Some((at, found)) = seen.as_ref()
        && at.elapsed() < GH_CHECKED
    {
        return found.clone();
    }
    let mut found = if gh_path().is_some() {
        submit_issue_target(&w.root)
    } else {
        None
    };
    if let Some(r) = &found
        && !gh(
            &["api", &format!("repos/{r}"), "--silent"],
            None,
            20,
            "window.ongoing_feedback",
        )
        .0
    {
        found = None;
    }
    *seen = Some((Instant::now(), found.clone()));
    found
}

fn fixes_do(w: &Where, what: &str, msg: &Value) -> Result<Value, String> {
    let found = repo(w);
    if what == "list" {
        let Some(found) = found else {
            return Ok(json!({"repo": null, "items": [], "can_write": false, "locations": []}));
        };
        let data = match load(w, &found) {
            Ok(data) => data,
            Err(e) => return Ok(json!({"repo": found, "error": e})),
        };
        save_list(&found, &data);
        let mut out = json!({"repo": found});
        for (k, v) in data.as_object().into_iter().flatten() {
            out[k] = v.clone();
        }
        return Ok(out);
    }
    if what == "shot" {
        return Ok(match shot_bytes(w, &msg["path"]) {
            Some(data) => json!({"data": base64::engine::general_purpose::STANDARD.encode(data)}),
            None => json!({"error": "no image"}),
        });
    }
    if !matches!(
        what,
        "merge" | "discard" | "reopen" | "reply" | "fix" | "stop"
    ) {
        return Err(format!(
            "fixes doesn't take {}",
            baude_wire::py::repr(&msg["what"])
        ));
    }
    let item = &msg["item"];
    if !item.is_object() || item.get("number").is_none() {
        return Err("fixes needs the issue, as list gave it".into());
    }
    let Some(found) = found else {
        return Err("GitHub isn't connected".into());
    };
    if !item["number"].is_i64() {
        return Err("fixes needs the issue, as list gave it".into());
    }
    let mut item = item.clone();
    item["key"] = parse_key(&fix_key(&item))?;
    let key = fix_key(&item);
    let code = code_repo(&w.root).unwrap_or_else(|| found.clone());
    let number = baude_wire::py::py_str(&item["number"]);
    let location = location_of(&item, &found);
    match what {
        "merge" => {
            let pr = &item["pr"];
            let pr_n = baude_wire::py::py_str(&pr["number"]);
            let mut args = vec![
                "pr",
                "merge",
                &pr_n,
                "--repo",
                &code,
                "--merge",
                "--delete-branch",
            ];
            let sha = text(&pr["sha"]).unwrap_or_default().to_owned();
            if !sha.is_empty() {
                args.extend(["--match-head-commit", &sha]);
            }
            must_gh(&args, None, 120)?;
            remove_worktree(w, &key);
            if code != location {
                let url = text(&pr["url"]).map_or_else(|| format!("{code}#{pr_n}"), str::to_owned);
                gh(
                    &[
                        "issue",
                        "close",
                        &number,
                        "--repo",
                        &location,
                        "--comment",
                        &format!("Merged: {url}"),
                    ],
                    None,
                    60,
                    "window.ongoing_feedback",
                );
            }
        }
        "discard" => {
            let pr_n = baude_wire::py::py_str(&item["pr"]["number"]);
            must_gh(
                &[
                    "pr",
                    "close",
                    &pr_n,
                    "--repo",
                    &code,
                    "--delete-branch",
                    "--comment",
                    "Discarded from Baude.",
                ],
                None,
                120,
            )?;
            let round = item["rounds"].as_i64().unwrap_or(0).max(1);
            let body = round_body(&code, "discarded", round, &machine());
            must_gh(
                &[
                    "issue",
                    "comment",
                    &number,
                    "--repo",
                    &location,
                    "--body-file",
                    "-",
                ],
                Some(&body),
                60,
            )?;
            remove_worktree(w, &key);
        }
        "reopen" => {
            must_gh(&["issue", "reopen", &number, "--repo", &location], None, 60)?;
        }
        "reply" => {
            let Some(said) = msg["text"]
                .as_str()
                .map(baude_wire::py::strip)
                .filter(|t| !t.is_empty())
            else {
                return Err("reply needs its text".into());
            };
            must_gh(
                &[
                    "issue",
                    "comment",
                    &number,
                    "--repo",
                    &location,
                    "--body-file",
                    "-",
                ],
                Some(said),
                60,
            )?;
            start_fix(w, &key, Some(said))?;
        }
        "fix" => start_fix(w, &key, None)?,
        _ => stop(&key),
    }
    Ok(json!({}))
}

/// fixes: its reply's fields (an error for a request that couldn't be done).
fn fixes_answer(w: &Where, msg: &Value) -> Value {
    let what = msg["what"].clone();
    let mut out = json!({"what": what});
    match fixes_do(w, what.as_str().unwrap_or_default(), msg) {
        Ok(fields) => {
            for (k, v) in fields.as_object().into_iter().flatten() {
                out[k] = v.clone();
            }
        }
        Err(e) => out["error"] = json!(e),
    }
    out
}

/// The fixes op, on a thread of its own as gh may take a while.
pub(crate) fn fixes(host: &Host, conn: u64, msg: &Value, checkout: &Path) {
    let w = Where::of(checkout);
    let (host, msg) = (host.clone(), msg.clone());
    tokio::task::spawn_blocking(move || {
        let fields = fixes_answer(&w, &msg);
        host.lock()
            .unwrap()
            .send(conn, reply(&msg, "fixes", fields));
    });
}

fn captures(given: &Value) -> Result<Vec<(Vec<u8>, i64, i64, Value)>, String> {
    let empty = Vec::new();
    let list = match given {
        _ if !truthy(given) => &empty,
        Value::Array(list) if list.len() <= 4 => list,
        _ => return Err("feedback has too many captures".into()),
    };
    let max = baude_wire::constants::IMAGE_BYTES_MAX as usize;
    let mut out = Vec::new();
    for cap in list {
        let Some(png) = cap["png"].as_str().filter(|_| cap.is_object()) else {
            return Err("feedback capture needs a PNG".into());
        };
        if png.len() > max.div_ceil(3) * 4 {
            return Err("feedback capture exceeds the image limit".into());
        }
        let png = base64::engine::general_purpose::STANDARD
            .decode(png)
            .map_err(|_| "feedback capture isn't base64".to_owned())?;
        if png.len() > max || crate::imagehead::mime_of(&png) != Some("image/png") {
            return Err("feedback capture isn't a PNG within the image limit".into());
        }
        let size = |v: &Value| {
            v.as_i64()
                .filter(|n| !v.is_boolean() && (1..=10000).contains(n))
        };
        let (Some(width), Some(height)) = (size(&cap["width"]), size(&cap["height"])) else {
            return Err("feedback capture has no size".into());
        };
        let regions = if truthy(&cap["regions"]) {
            cap["regions"].clone()
        } else {
            json!([])
        };
        let bad = !regions.as_array().is_some_and(|r| {
            r.len() <= 20
                && r.iter().all(|r| {
                    r.as_array().is_some_and(|r| {
                        r.len() == 4 && r.iter().all(Value::is_i64) && {
                            let v: Vec<i64> = r.iter().map(|n| n.as_i64().unwrap()).collect();
                            v[0] >= 0
                                && v[1] >= 0
                                && v[2] > 0
                                && v[3] > 0
                                && v[0] + v[2] <= width
                                && v[1] + v[3] <= height
                        }
                    })
                })
        });
        if bad {
            return Err("feedback capture has invalid regions".into());
        }
        out.push((png, width, height, regions));
    }
    Ok(out)
}

fn feedback_run(w: &Where, dir: &Path, me_name: &str, msg: &Value) -> (&'static str, Value) {
    let fail = |e: String| ("error", json!({"error": e}));
    let Some(repo) = submit_issue_target(&w.root) else {
        return fail(say("host_errors.feedback_no_target", &[]));
    };
    if truthy(&msg["check"]) {
        return ("feedback_target", json!({"repo": repo}));
    }
    let context: Vec<String> = msg["context"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_owned))
        .collect();
    let caps = match captures(&msg["captures"]) {
        Ok(caps) => caps,
        Err(e) => return fail(e),
    };
    let note = msg["note"]
        .as_str()
        .filter(|n| crate::state::id(&json!(n)).is_some());
    let (Some(said), Some(note)) = (
        msg["text"]
            .as_str()
            .filter(|t| !baude_wire::py::strip(t).is_empty() || !caps.is_empty()),
        note,
    ) else {
        return fail("feedback needs its text and its note's id".into());
    };
    let first = baude_wire::py::splitlines(said)
        .into_iter()
        .map(|l| baude_wire::py::strip(baude_wire::py::strip(l).trim_start_matches('#')).to_owned())
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| "Feedback".into());
    let title = if first.chars().count() <= 90 {
        first
    } else {
        first
            .chars()
            .take(89)
            .collect::<String>()
            .trim_end()
            .to_owned()
            + "…"
    };
    let token = format!("`baude-note-{note}`");
    let mark = format!("_Sent from Baude for Android's Send Feedback, through {me_name}_ {token}");
    // (one filing a note at a time: another for it waits, and has what it made)
    let deadline = Instant::now() + Duration::from_secs(120);
    let mine = loop {
        {
            let mut guard = FILING.lock().unwrap();
            let filing = guard.get_or_insert_with(BTreeMap::new);
            if !filing.contains_key(note) {
                filing.insert(note.to_owned(), Value::Null);
                break true;
            }
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let filed_path = dir.join("feedback-filed.json");
    let filed = read_json(&filed_path)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let unclaim = || {
        FILING
            .lock()
            .unwrap()
            .get_or_insert_with(BTreeMap::new)
            .remove(note);
    };
    if let Some(made) = filed.get(note) {
        if mine {
            unclaim();
        }
        let mut out = json!({"repo": repo});
        for (k, v) in made.as_object().into_iter().flatten() {
            out[k] = v.clone();
        }
        return ("feedback_filed", out);
    }
    if !mine {
        return fail(say("host_errors.feedback_filing", &[]));
    }
    let result = file(
        w, dir, note, said, &context, &caps, &title, &mark, &token, &repo,
    );
    unclaim();
    result
}

#[allow(clippy::too_many_arguments)]
fn file(
    w: &Where,
    dir: &Path,
    note: &str,
    said: &str,
    context: &[String],
    caps: &[(Vec<u8>, i64, i64, Value)],
    title: &str,
    mark: &str,
    token: &str,
    repo: &str,
) -> (&'static str, Value) {
    let fail = |e: String| ("error", json!({"error": e}));
    let folder = data_dir(&["baude", "feedback", &format!("android-{note}")]);
    if let Err(e) = fs::create_dir_all(&folder) {
        return fail(e.to_string());
    }
    let mut lines = vec![
        format!("# Feedback {}", local_time("%Y-%m-%d %H:%M")),
        String::new(),
        baude_wire::py::strip(said).to_owned(),
        String::new(),
    ];
    let context_lines: Vec<String> = context
        .iter()
        .take(20)
        .map(|c| format!("- {}", c.chars().take(300).collect::<String>()))
        .collect();
    if !context.is_empty() {
        lines.extend(["## Context".to_owned(), String::new()]);
        lines.extend(context_lines.iter().cloned());
        lines.push(String::new());
    }
    for (n, (png, ..)) in caps.iter().enumerate() {
        let n = n + 1;
        let _ = fs::write(folder.join(format!("capture-{n}.png")), png);
        lines.extend([
            format!("## Capture {n}"),
            String::new(),
            format!("![capture {n}](capture-{n}.png)"),
            String::new(),
        ]);
    }
    let _ = crate::state::write_strict(
        &folder.join("feedback.md"),
        lines.join("\n").as_bytes(),
        None,
    );
    let shots: Vec<Value> = caps
        .iter()
        .enumerate()
        .map(|(n, (_, w, h, r))| json!({"image": format!("capture-{}.png", n + 1), "size": [w, h], "regions": r, "text": []}))
        .collect();
    let _ = crate::atomic::write_json(
        &folder.join("captures.json"),
        &json!(shots),
        Some(1),
        crate::atomic::Options {
            mode: None,
            strict: true,
        },
    );
    let shown = if caps.is_empty() {
        BTreeMap::new()
    } else {
        upload_note_pictures(&w.root, &folder, repo, &format!("baude-note-{note}"))
    };
    let mut body: String = {
        let t = baude_wire::py::strip(said);
        if t.is_empty() {
            "(no text)".to_owned()
        } else {
            t.chars().take(60000).collect()
        }
    };
    if !context.is_empty() {
        body += &format!("\n\n## Context\n{}", context_lines.join("\n"));
    }
    for n in 1..=caps.len() {
        body += &match shown.get(&n) {
            Some(at) => format!("\n\n## Capture {n}\n\n![capture {n}]({at})"),
            None => format!(
                "\n\n## Capture {n}\n\n_(Capture {n}: kept with the note in Baude, not uploaded.)_"
            ),
        };
    }
    body += &format!("\n\n{mark}\n");
    let search = format!("\"baude-note-{note}\" in:body");
    let (ok, out) = gh(
        &[
            "issue",
            "list",
            "--repo",
            repo,
            "--state",
            "all",
            "--limit",
            "5",
            "--search",
            &search,
            "--json",
            "number,url,body",
        ],
        None,
        60,
        "fixes.send_feedback",
    );
    if !ok {
        return fail(if out.is_empty() {
            say("host_errors.gh_list_failed", &[])
        } else {
            out
        });
    }
    let mut made = serde_json::from_str::<Value>(if out.is_empty() { "[]" } else { &out })
        .ok()
        .and_then(|l| l.as_array().cloned())
        .and_then(|l| {
            l.into_iter().find(|i| {
                i["body"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_end()
                    .ends_with(token)
            })
        });
    if made.is_none() {
        let (ok, out) = gh(
            &[
                "issue",
                "create",
                "--repo",
                repo,
                "--title",
                title,
                "--body-file",
                "-",
            ],
            Some(&body),
            60,
            "fixes.send_feedback",
        );
        let url = ok
            .then(|| {
                out.lines()
                    .find(|l| l.starts_with("https://"))
                    .map(str::to_owned)
            })
            .flatten();
        let Some(url) = url else {
            return fail(if out.is_empty() {
                say("host_errors.gh_create_failed", &[])
            } else {
                out
            });
        };
        let number = url.split("/issues/").nth(1).and_then(|n| {
            n.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<i64>()
                .ok()
        });
        made = Some(json!({"url": url, "number": number}));
    }
    let made = made.unwrap();
    let entry =
        json!({"url": made["url"], "number": made.get("number").cloned().unwrap_or(Value::Null)});
    let filed_path = dir.join("feedback-filed.json");
    let mut filed = read_json(&filed_path)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    filed[note] = entry.clone();
    let _ = crate::atomic::write_json(
        &filed_path,
        &filed,
        Some(1),
        crate::atomic::Options::default(),
    );
    let _ = crate::atomic::write_json(
        &folder.join("issue.json"),
        &json!({"url": entry["url"], "number": entry["number"], "repo": repo}),
        Some(1),
        crate::atomic::Options::default(),
    );
    eprintln!(
        "feedback {note} filed on {repo}: {}",
        baude_wire::py::py_str(&entry["url"])
    );
    (
        "feedback_filed",
        json!({"url": entry["url"], "number": entry["number"], "repo": repo}),
    )
}

const NOTE_PICTURES_BRANCH: &str = "feedback-shots";

/// fixes.upload_note_pictures: a note's captures (each one's marked picture if it has one) put on repo's
/// NOTE_PICTURES_BRANCH under its mark, never on the code's own (public) repo: {capture number: its address}.
fn upload_note_pictures(
    root: &Path,
    folder: &Path,
    repo: &str,
    mark: &str,
) -> BTreeMap<usize, String> {
    let mut made = BTreeMap::new();
    if code_repo(root).as_deref() == Some(repo) {
        return made;
    }
    let mut numbers: Vec<usize> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name.strip_prefix("capture-")?.strip_suffix(".png")?;
            (n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty())
                .then(|| n.parse().ok())
                .flatten()
        })
        .collect();
    numbers.sort();
    let mut pics = Vec::new();
    for n in numbers {
        let marked = format!("capture-{n}-marked.png");
        let name = if folder.join(&marked).exists() {
            marked
        } else {
            format!("capture-{n}.png")
        };
        if let Ok(data) = fs::read(folder.join(&name)) {
            pics.push((n, name, data));
        }
    }
    if pics.is_empty() || !note_pictures_branch(repo) {
        return made;
    }
    for (n, name, data) in pics {
        let path = format!("{mark}/{name}");
        let body = baude_wire::py::dumps(&json!({"message": format!("{mark}: {name}"),
            "content": base64::engine::general_purpose::STANDARD.encode(data), "branch": NOTE_PICTURES_BRANCH}));
        let (ok, out) = gh(
            &[
                "api",
                "-X",
                "PUT",
                &format!("repos/{repo}/contents/{path}"),
                "--input",
                "-",
            ],
            Some(&body),
            60,
            "fixes.send_feedback",
        );
        if ok || out.contains("wasn't supplied") {
            made.insert(
                n,
                format!("https://github.com/{repo}/blob/{NOTE_PICTURES_BRANCH}/{path}?raw=true"),
            );
        }
    }
    made
}

fn note_pictures_branch(repo: &str) -> bool {
    let feature = "fixes.send_feedback";
    let branch_ref = format!("repos/{repo}/git/ref/heads/{NOTE_PICTURES_BRANCH}");
    if gh(&["api", &branch_ref], None, 60, feature).0 {
        return true;
    }
    let (ok, default) = gh(
        &["api", &format!("repos/{repo}"), "--jq", ".default_branch"],
        None,
        60,
        feature,
    );
    if !ok || default.is_empty() {
        return false;
    }
    let head = format!("repos/{repo}/git/ref/heads/{default}");
    let (mut ok, mut sha) = gh(&["api", &head, "--jq", ".object.sha"], None, 60, feature);
    if !ok && sha.to_lowercase().contains("empty") {
        let readme = base64::engine::general_purpose::STANDARD.encode(
            b"Pictures of notes filed by Baude's Send Feedback, on the feedback-shots branch.\n",
        );
        let body = baude_wire::py::dumps(
            &json!({"message": "Pictures of Send Feedback's notes", "content": readme}),
        );
        gh(
            &[
                "api",
                "-X",
                "PUT",
                &format!("repos/{repo}/contents/README.md"),
                "--input",
                "-",
            ],
            Some(&body),
            60,
            feature,
        );
        (ok, sha) = gh(&["api", &head, "--jq", ".object.sha"], None, 60, feature);
    }
    if !ok || sha.is_empty() {
        return false;
    }
    let (made, _) = gh(
        &[
            "api",
            "-X",
            "POST",
            &format!("repos/{repo}/git/refs"),
            "-f",
            &format!("ref=refs/heads/{NOTE_PICTURES_BRANCH}"),
            "-f",
            &format!("sha={sha}"),
        ],
        None,
        60,
        feature,
    );
    made || gh(&["api", &branch_ref], None, 60, feature).0
}

/// time.strftime(format) in local time, for the two formats used here.
fn local_time(format: &str) -> String {
    let t = now() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format
        .replace("%Y", &format!("{:04}", tm.tm_year + 1900))
        .replace("%m", &format!("{:02}", tm.tm_mon + 1))
        .replace("%d", &format!("{:02}", tm.tm_mday))
        .replace("%H", &format!("{:02}", tm.tm_hour))
        .replace("%M", &format!("{:02}", tm.tm_min))
}

/// feedback: a head's note filed by this host's gh, on a thread of its own.
pub(crate) fn feedback(
    host: &Host,
    conn: u64,
    msg: &Value,
    checkout: &Path,
    dir: &Path,
    me_name: &str,
) {
    let w = Where::of(checkout);
    let (host, msg, dir, me_name) = (
        host.clone(),
        msg.clone(),
        dir.to_path_buf(),
        me_name.to_owned(),
    );
    tokio::task::spawn_blocking(move || {
        let (kind, fields) = feedback_run(&w, &dir, &me_name, &msg);
        let answer = if kind == "error" {
            error(&msg, fields["error"].as_str().unwrap_or_default())
        } else {
            reply(&msg, kind, fields)
        };
        host.lock().unwrap().send(conn, answer);
    });
}
