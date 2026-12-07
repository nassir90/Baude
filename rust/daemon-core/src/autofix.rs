//! Auto-fix (Python's baudelib/autofix.py): a chat's host following the pull request of the chat's branch for it.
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

use serde_json::{Value, json};

use crate::{
    server::{Host, Server, reply},
    state::{Session, now, text, truthy},
    wording::say,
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
    Missing(Value, String),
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

/// gh's JSON answer.
fn gh(args: &[&str], timeout: u64) -> Result<Value, GhFailed> {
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
    serde_json::from_slice(&out.stdout)
        .map_err(|_| GhFailed::Other("gh's answer isn't JSON".into()))
}

fn login() -> Result<String, GhFailed> {
    if let Some(me) = LOGIN.lock().unwrap().clone() {
        return Ok(me);
    }
    let got = gh(&["api", "user"], 30)?;
    let me = text(&got["login"])
        .filter(|l| !l.is_empty())
        .ok_or_else(|| GhFailed::Other("gh didn't say who it's signed in as".into()))?;
    *LOGIN.lock().unwrap() = Some(me.to_owned());
    Ok(me.to_owned())
}

fn git(cwd: &Path, args: &[&str]) -> String {
    Command::new("git")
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

/// gitread.github_repo: owner/name of the GitHub repository origin points at.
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

/// The open pull request of the branch checked out in cwd: {repo, number, url, title, branch}.
fn find(cwd: &Path) -> Result<Value, GhFailed> {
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
    let got = gh(
        &[
            "pr",
            "list",
            "--repo",
            &repo,
            "--head",
            &branch,
            "--state",
            "open",
            "--limit",
            "30",
            "--json",
            "number,title,url,headRepositoryOwner",
        ],
        30,
    )?;
    let owner = repo.split('/').next().unwrap_or_default().to_lowercase();
    let p = got.as_array().into_iter().flatten().find(|p| {
        p.is_object()
            && baude_wire::py::py_str(&p["headRepositoryOwner"]["login"]).to_lowercase() == owner
            && truthy(&p["headRepositoryOwner"]["login"])
    });
    let Some(p) = p else {
        return Err(GhFailed::Other(say(
            "autofix.no_pr",
            &[("branch", json!(branch))],
        )));
    };
    let title: String = if truthy(&p["title"]) {
        baude_wire::py::py_str(&p["title"])
    } else {
        String::new()
    }
    .chars()
    .take(300)
    .collect();
    Ok(
        json!({"repo": repo, "number": p["number"].as_i64().unwrap_or(0),
              "url": if truthy(&p["url"]) { baude_wire::py::py_str(&p["url"]) } else { String::new() },
              "title": title, "branch": branch}),
    )
}

/// What heads are told of it (the wire's AutoFix), or null while it's off.
pub(crate) fn listing(af: &Value) -> Value {
    if !truthy(af) {
        return Value::Null;
    }
    json!({"repo": af["repo"], "number": af["number"], "url": text(&af["url"]).unwrap_or_default(),
           "title": text(&af["title"]).unwrap_or_default(), "error": af["error"]})
}

/// GitHub's time (2026-11-25T10:00:00Z) as an epoch.
fn when(stamp: &Value) -> Option<f64> {
    let s = stamp.as_str()?;
    if s.len() != 20 || !s.ends_with('Z') {
        return None;
    }
    crate::search::ref_epoch(stamp)
}

fn mine(at: Option<f64>, turns: &[Value]) -> bool {
    at.is_some_and(|at| {
        turns.iter().any(|t| {
            let (a, b) = (
                t[0].as_f64().unwrap_or(f64::NAN),
                t[1].as_f64().unwrap_or(f64::NAN),
            );
            a - PAD <= at && at <= b + PAD
        })
    })
}

fn upper(v: &Value) -> String {
    if truthy(v) {
        baude_wire::py::py_str(v).to_uppercase()
    } else {
        String::new()
    }
}

/// af after a read: (af as it's kept now, or None once merged or closed; what's new on it).
fn look(
    af: &Value,
    view: &Value,
    lines: &[Value],
    at_now: f64,
    me: Option<&str>,
    began: Option<f64>,
) -> (Option<Value>, Vec<Value>) {
    if matches!(upper(&view["state"]).as_str(), "MERGED" | "CLOSED") {
        return (None, Vec::new());
    }
    let mut found = Vec::new();
    let mut failing: Vec<Value> = Vec::new();
    let was_failing = af["failing"].as_array().cloned().unwrap_or_default();
    for c in view["statusCheckRollup"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c.is_object())
    {
        let name = [&c["name"], &c["context"]]
            .into_iter()
            .find(|v| truthy(v))
            .map_or("?".into(), baude_wire::py::py_str);
        let failed = FAILED.contains(
            &upper(if truthy(&c["conclusion"]) {
                &c["conclusion"]
            } else {
                &c["state"]
            })
            .as_str(),
        );
        let url = [&c["detailsUrl"], &c["targetUrl"]]
            .into_iter()
            .find(|v| truthy(v))
            .map_or(String::new(), baude_wire::py::py_str);
        let head = if truthy(&view["headRefOid"]) {
            baude_wire::py::py_str(&view["headRefOid"])
        } else {
            url.clone()
        };
        let key = json!(format!("{name} {head}"));
        if failed && !failing.contains(&key) {
            failing.push(key.clone());
            if !was_failing.contains(&key) {
                found.push(json!({"kind": "check", "name": name, "url": url}));
            }
        }
    }
    let conflict = upper(&view["mergeable"]) == "CONFLICTING";
    if conflict && !truthy(&af["conflict"]) {
        found.push(
            json!({"kind": "conflict", "base": text(&view["baseRefName"]).unwrap_or_default()}),
        );
    }
    let mut seen: BTreeSet<String> = af["seen"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect();
    let mut said: Vec<Value> = Vec::new();
    let waiting: Vec<Value> = af["waiting"].as_array().cloned().unwrap_or_default();
    let held: Vec<&Value> = waiting.iter().map(|f| &f["id"]).collect();
    let mut turns: Vec<Value> = af["turns"].as_array().cloned().unwrap_or_default();
    if let Some(began) = began {
        turns.push(json!([began, at_now + 60.0]));
    }
    let since = af["since"].as_f64().unwrap_or(0.0);
    let mut comments: Vec<(&str, &Value, &Value, &Value)> = Vec::new();
    for c in view["comments"].as_array().into_iter().flatten() {
        comments.push(("comment", c, &c["createdAt"], &c["url"]));
    }
    for c in view["reviews"].as_array().into_iter().flatten() {
        comments.push(("review", c, &c["submittedAt"], &c["url"]));
    }
    for c in lines {
        comments.push(("line", c, &c["created_at"], &c["html_url"]));
    }
    for (kind, c, stamp, url) in comments {
        if !c.is_object() || c["id"].is_null() {
            continue;
        }
        let cid = format!("{kind}:{}", baude_wire::py::py_str(&c["id"]));
        let at = when(stamp);
        if seen.contains(&cid)
            || held.contains(&&json!(cid))
            || at.is_none_or(|at| at < since - PAD)
        {
            continue;
        }
        let body = baude_wire::py::strip(c["body"].as_str().unwrap_or_default()).to_owned();
        let state = upper(&c["state"]);
        if kind == "review" && body.is_empty() && state != "CHANGES_REQUESTED" {
            continue;
        }
        let author = if truthy(&c["author"]) {
            &c["author"]
        } else {
            &c["user"]
        };
        let who = if truthy(&author["login"]) {
            baude_wire::py::py_str(&author["login"])
        } else {
            "?".into()
        };
        if me.is_some_and(|me| !me.is_empty() && who == me) && mine(at, &turns) {
            seen.insert(cid.clone());
            said.push(json!(cid));
            continue;
        }
        let mut item = json!({"kind": "comment", "id": cid, "who": who, "url": if truthy(url) { baude_wire::py::py_str(url) } else { String::new() }});
        let association = upper(if truthy(&c["authorAssociation"]) {
            &c["authorAssociation"]
        } else {
            &c["author_association"]
        });
        if TRUSTED.contains(&association.as_str()) {
            item["body"] = json!(body.chars().take(BODY_MAX).collect::<String>());
            if kind == "line" && truthy(&c["path"]) {
                item["path"] = c["path"].clone();
            }
            if kind == "review" {
                item["state"] = json!(state.to_lowercase().replace('_', " "));
            }
        } else {
            item["outside"] = json!(true);
        }
        found.push(item);
    }
    let mut all_seen: Vec<Value> = af["seen"].as_array().cloned().unwrap_or_default();
    all_seen.extend(said);
    let skip = all_seen.len().saturating_sub(SEEN_KEPT);
    let mut kept = af.clone();
    kept["failing"] = json!(failing);
    kept["conflict"] = json!(conflict);
    kept["seen"] = json!(all_seen[skip..]);
    let title = [&view["title"], &af["title"]]
        .into_iter()
        .find(|v| truthy(v))
        .map_or(String::new(), baude_wire::py::py_str);
    kept["title"] = json!(title.chars().take(300).collect::<String>());
    kept["url"] = if truthy(&view["url"]) {
        view["url"].clone()
    } else {
        af["url"].clone()
    };
    kept["error"] = Value::Null;
    kept["fails"] = json!(0);
    kept["signed_out"] = json!(0);
    kept["next"] = baude_wire::py::float(at_now + every());
    if !found.is_empty() {
        let mut all = waiting;
        all.extend(found.iter().cloned());
        kept["waiting"] = json!(all);
    }
    (Some(kept), found)
}

/// The message the chat's sent: what needs fixing on its pull request.
fn told(af: &Value, found: &[Value]) -> String {
    let asks: Vec<&Value> = found.iter().filter(|f| !truthy(&f["outside"])).collect();
    let at = [
        ("number", af["number"].clone()),
        ("repo", af["repo"].clone()),
    ];
    let mut lines = vec![
        say(
            if asks.is_empty() {
                "autofix.about"
            } else {
                "autofix.intro"
            },
            &at,
        ),
        String::new(),
    ];
    for f in found {
        if f["kind"] == "check" {
            let name = ("name", f["name"].clone());
            lines.push(format!(
                "- {}",
                if truthy(&f["url"]) {
                    say("autofix.failing_at", &[name, ("url", f["url"].clone())])
                } else {
                    say("autofix.failing", &[name])
                }
            ));
        } else if f["kind"] == "conflict" {
            let base = if truthy(&f["base"]) {
                f["base"].clone()
            } else {
                json!("main")
            };
            lines.push(format!("- {}", say("autofix.conflict", &[("base", base)])));
        }
    }
    for f in &asks {
        if f["kind"] != "comment" {
            continue;
        }
        let who = ("who", f["who"].clone());
        let head = if truthy(&f["state"]) {
            say("autofix.review", &[who, ("state", f["state"].clone())])
        } else if truthy(&f["path"]) {
            say("autofix.comment_on", &[who, ("path", f["path"].clone())])
        } else {
            say("autofix.comment", &[who])
        };
        let url = if truthy(&f["url"]) {
            format!(" {}", baude_wire::py::py_str(&f["url"]))
        } else {
            String::new()
        };
        lines.extend([String::new(), head + &url]);
        lines.extend(
            baude_wire::py::splitlines(f["body"].as_str().unwrap_or_default())
                .into_iter()
                .map(|l| format!("> {l}")),
        );
    }
    let outside: Vec<&Value> = found.iter().filter(|f| truthy(&f["outside"])).collect();
    if !outside.is_empty() {
        if lines.last().is_some_and(|l| !l.is_empty()) {
            lines.push(String::new());
        }
        lines.extend(
            outside
                .iter()
                .map(|f| format!("- {}", say("autofix.outside", &[("who", f["who"].clone())]))),
        );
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
    let Some(af) = session.meta.get_mut("autofix").filter(|af| truthy(af)) else {
        return;
    };
    let mut turns = af["turns"].as_array().cloned().unwrap_or_default();
    let skip = turns.len().saturating_sub(TURNS_KEPT - 1);
    turns.drain(..skip);
    turns.push(json!([
        baude_wire::py::float(began),
        baude_wire::py::float(at_now)
    ]));
    af["turns"] = json!(turns);
}

fn sender(server: &Server) -> Value {
    json!({"kind": "host", "name": say("autofix.title", &[]), "host": server.id(), "host_name": server.name()})
}

/// A note in the chat (a system message its apps show as one): to those viewing it now, else held for the next.
fn note(server: &Server, session: &mut Session, said: &str) {
    if session.viewers.is_empty() {
        session.meta["autofix_note"] = json!(said);
        return;
    }
    let sid = session.session_id().to_owned();
    for conn in session.viewers.keys() {
        server.send(*conn, json!({"op": "claude", "session": sid, "msg": {"type": "system", "subtype": "informational", "content": said}}));
    }
}

/// A note held for the chat sent conn, just attached, once its attach is answered.
pub(crate) fn held(server: &Server, session: &mut Session, conn: u64) {
    let Some(said) = session
        .meta
        .as_object_mut()
        .unwrap()
        .shift_remove("autofix_note")
    else {
        return;
    };
    let Some(said) = said.as_str().filter(|s| !s.is_empty()).map(str::to_owned) else {
        return;
    };
    let _ = session.save(&server.dir);
    HELD.lock().unwrap().push((
        Instant::now() + Duration::from_millis(500),
        conn,
        session.session_id().to_owned(),
        said,
    ));
}

/// What's waiting for the chat sent it, as a message from Auto-fix.
fn send(server: &mut Server, sid: &str) {
    let Some(af) = server.sessions.get(sid).map(|s| s.meta["autofix"].clone()) else {
        return;
    };
    let found = af["waiting"].as_array().cloned().unwrap_or_default();
    if found.is_empty() {
        return;
    }
    let message = json!({"type": "user", "uuid": uuid::Uuid::new_v4().to_string(),
                         "message": {"role": "user", "content": told(&af, &found)}});
    let from = sender(server);
    let sent = crate::sessions::take_input(server, sid, message, from);
    let Some(session) = server.sessions.get_mut(sid) else {
        return;
    };
    let Some(af) = session.meta.get_mut("autofix").filter(|af| truthy(af)) else {
        return;
    };
    if let Err(e) = sent {
        af["error"] = json!(e);
        af["retry"] = baude_wire::py::float(now() + AGAIN);
        eprintln!("baude-server: auto-fix of {sid} couldn't be sent: {e}");
        return;
    }
    let mut seen = af["seen"].as_array().cloned().unwrap_or_default();
    seen.extend(
        found
            .iter()
            .filter(|f| truthy(&f["id"]))
            .map(|f| f["id"].clone()),
    );
    let skip = seen.len().saturating_sub(SEEN_KEPT);
    af["seen"] = json!(seen[skip..]);
    af["waiting"] = json!([]);
    af["retry"] = json!(0);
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
        let af = s.meta["autofix"].clone();
        if !truthy(&af)
            || s.deleting.is_some()
            || truthy(&s.meta["archived"])
            || truthy(&s.meta["desktop"])
        {
            continue;
        }
        let waiting = af["waiting"].as_array().is_some_and(|w| !w.is_empty());
        if waiting && !s.busy && af["retry"].as_f64().unwrap_or(0.0) <= at_now {
            send(server, &sid);
        }
        let mut reading = READING.lock().unwrap();
        if reading.contains(&sid) {
            continue;
        }
        if af["next"].as_f64().unwrap_or(0.0) <= at_now {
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
fn read(host: &Host, sid: &str, af: &Value) {
    let number = baude_wire::py::py_str(&af["number"]);
    let repo = text(&af["repo"]).unwrap_or_default().to_owned();
    let got = (|| {
        let me = login()?;
        let view = gh(
            &["pr", "view", &number, "--repo", &repo, "--json", VIEW],
            30,
        )?;
        let lines = gh(
            &[
                "api",
                &format!(
                    "repos/{repo}/pulls/{number}/comments?per_page=100&sort=created&direction=desc"
                ),
            ],
            30,
        )?;
        Ok::<_, GhFailed>((me, view, lines.as_array().cloned().unwrap_or_default()))
    })();
    let mut server = host.lock().unwrap();
    READING.lock().unwrap().remove(sid);
    let at_now = now();
    let Some(mut session) = server.sessions.remove(sid) else {
        return;
    };
    let have = session.meta["autofix"].clone();
    if session.deleting.is_some()
        || !truthy(&have)
        || (have["repo"].clone(), have["number"].clone())
            != (af["repo"].clone(), af["number"].clone())
    {
        server.sessions.insert(sid.to_owned(), session);
        return;
    }
    let mut send_now = false;
    match got {
        Err(e) => {
            let fails = have["fails"].as_i64().unwrap_or(0) + 1;
            let signed_out = if matches!(e, GhFailed::SignedOut(_)) {
                have["signed_out"].as_i64().unwrap_or(0) + 1
            } else {
                0
            };
            eprintln!("baude-server: auto-fix of {sid}: {}", e.said());
            if signed_out >= STOP_AFTER {
                session
                    .meta
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("autofix");
                note(
                    &server,
                    &mut session,
                    &say("autofix.stopped", &[("why", json!(e.said()))]),
                );
            } else {
                let mut kept = have.clone();
                kept["error"] = json!(e.said());
                kept["fails"] = json!(fails);
                kept["signed_out"] = json!(signed_out);
                kept["next"] = baude_wire::py::float(
                    at_now + (AGAIN * 2f64.powi(fails as i32 - 1)).min(AGAIN_MAX),
                );
                session.meta["autofix"] = kept;
            }
        }
        Ok((me, view, lines)) => {
            let began = if session.busy {
                session.turn_began
            } else {
                None
            };
            let (kept, found) = look(&have, &view, &lines, at_now, Some(&me), began);
            match kept {
                None => {
                    session
                        .meta
                        .as_object_mut()
                        .unwrap()
                        .shift_remove("autofix");
                    eprintln!(
                        "baude-server: auto-fix of {sid}: #{number} is {}, off",
                        baude_wire::py::py_str(&view["state"]).to_lowercase()
                    );
                }
                Some(kept) => {
                    session.meta["autofix"] = kept;
                    if !found.is_empty() {
                        let kinds: Vec<String> = found
                            .iter()
                            .map(|f| baude_wire::py::py_str(&f["kind"]))
                            .collect();
                        eprintln!(
                            "baude-server: auto-fix of {sid}: new on #{number}: {}",
                            kinds.join(", ")
                        );
                        send_now = !session.busy;
                    }
                }
            }
        }
    }
    let _ = session.save(&server.dir);
    let changed = listing(&session.meta["autofix"]) != listing(&have);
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
            if server.stopped {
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
                server.send(conn, json!({"op": "claude", "session": sid, "msg": {"type": "system", "subtype": "informational", "content": said}}));
            }
            due(&host, &mut server);
        }
    });
}

/// autofix {session, on?}: a chat's Auto-fix turned on or off, or as it is; on a thread of its own, as git and gh take
/// a while.
pub(crate) fn op(host: &Host, server: &Server, conn: u64, msg: &Value) -> Option<Value> {
    let sid = text(&msg["session"]).unwrap_or_default().to_owned();
    let on = msg["on"].clone();
    let fail = |e: String| Some(reply(msg, "error", json!({"error": e, "plain": true})));
    let Some(session) = server.sessions.get(&sid) else {
        return fail(format!("no session {sid}"));
    };
    if on != json!(false) && truthy(&session.meta["desktop"]) {
        return fail(say("autofix.not_desktop", &[]));
    }
    let cwd = text(&session.meta["cwd"]).unwrap_or_default().to_owned();
    let (host, msg) = (host.clone(), msg.clone());
    tokio::task::spawn_blocking(move || {
        let pr = if on == json!(true) {
            Some(find(Path::new(&cwd)))
        } else {
            None
        };
        let mut guard = host.lock().unwrap();
        let server = &mut *guard;
        let answer = match pr {
            Some(Err(GhFailed::Missing(dep, e))) => reply(
                &msg,
                "error",
                json!({"error": e, "plain": true, "missing": dep}),
            ),
            Some(Err(e)) => reply(&msg, "error", json!({"error": e.said(), "plain": true})),
            pr => match server
                .sessions
                .get_mut(&sid)
                .filter(|s| s.deleting.is_none())
            {
                None => reply(
                    &msg,
                    "error",
                    json!({"error": format!("no session {sid}"), "plain": true}),
                ),
                Some(s) => {
                    let af = &s.meta["autofix"];
                    if let Some(Ok(pr)) = pr {
                        if !(truthy(af) && af["repo"] == pr["repo"] && af["number"] == pr["number"])
                        {
                            let at = baude_wire::py::float(now());
                            let mut started = pr.clone();
                            for (k, v) in [
                                ("since", at.clone()),
                                ("next", at),
                                ("failing", json!([])),
                                ("conflict", json!(false)),
                                ("seen", json!([])),
                                ("turns", json!([])),
                                ("waiting", json!([])),
                                ("error", Value::Null),
                            ] {
                                started[k] = v;
                            }
                            s.meta["autofix"] = started;
                        }
                    } else if on == json!(false) {
                        s.meta.as_object_mut().unwrap().shift_remove("autofix");
                    }
                    let listed = listing(&s.meta["autofix"]);
                    if !on.is_null() {
                        let _ = s.save(&server.dir);
                        server.dirty = true;
                    }
                    reply(
                        &msg,
                        "autofix",
                        json!({"session": msg["session"], "autofix": listed}),
                    )
                }
            },
        };
        server.send(conn, answer);
    });
    None
}
