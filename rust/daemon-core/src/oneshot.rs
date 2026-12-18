//! `baude-daemon oneshot` (the baude-oneshot command): one chat in a host process, this machine's, another's over
//! ssh (--host) or a mesh member's (--member), started (or carried on with --resume) with a prompt, attached to,
//! and what its claude says streamed to stdout as JSON lines, as `claude -p --output-format stream-json` writes
//! them. Its first line is {"type": "baude", "event": "started"|"attached", "session": {...}, "host", "host_id"}.
//!
//! With --input, each line on stdin is a stream-json message for claude (another user message, or a
//! control_response); without it, what claude asks is denied, unless --ask-timeout leaves it to the host. Exit: 0;
//! 1 if the turn's result was an error or claude ended first; 2 if the host couldn't be reached or refused; 3 if
//! the host went before the turn's end. Inside a Bot task's run, the chat nests under that Bot.

use std::io::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::cli::Line;

const MODES: &[&str] = &[
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "dontAsk",
    "bypassPermissions",
];

#[derive(Default)]
struct Args {
    prompt: Option<String>,
    host: Option<String>,
    member: Option<String>,
    group: Option<String>,
    cwd: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    title: Option<String>,
    system: Option<String>,
    add_dirs: Vec<String>,
    allow: Vec<String>,
    deny: Vec<String>,
    fork_from: Option<String>,
    resume: Option<String>,
    follow: bool,
    partial: bool,
    input: bool,
    ask_timeout: Option<f64>,
    ask_default: Option<String>,
}

const USAGE: &str = "usage: baude-oneshot [--host DEST | --member ID] [--group G] [--cwd DIR] [--model M] [--effort E] \
                     [--mode MODE] [--title T] [--system TEXT] [--add-dir DIR]... [--allow RULE]... [--deny RULE]... \
                     [--fork-from SESSION] [--resume SESSION] [--follow] [--input] [--partial] \
                     [--ask-timeout S [--ask-default allow|deny]] PROMPT";

fn parse(given: &[String]) -> std::result::Result<Args, String> {
    let mut a = Args::default();
    let mut it = given.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--host" => a.host = Some(value()?),
            "--member" => a.member = Some(value()?),
            "--group" => a.group = Some(value()?),
            "--cwd" => a.cwd = Some(value()?),
            "--model" => a.model = Some(value()?),
            "--effort" => a.effort = Some(value()?),
            "--mode" => {
                let m = value()?;
                if !MODES.contains(&m.as_str()) {
                    return Err(format!("--mode is one of {}", MODES.join(", ")));
                }
                a.mode = Some(m);
            }
            "--title" => a.title = Some(value()?),
            "--system" => a.system = Some(value()?),
            "--add-dir" => a.add_dirs.push(value()?),
            "--allow" => a.allow.push(value()?),
            "--deny" => a.deny.push(value()?),
            "--fork-from" => a.fork_from = Some(value()?),
            "--resume" => a.resume = Some(value()?),
            "--follow" => a.follow = true,
            "--partial" => a.partial = true,
            "--input" => a.input = true,
            "--ask-timeout" => {
                a.ask_timeout = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--ask-timeout takes seconds")?,
                )
            }
            "--ask-default" => {
                let d = value()?;
                if d != "allow" && d != "deny" {
                    return Err("--ask-default is allow or deny".into());
                }
                a.ask_default = Some(d);
            }
            "-h" | "--help" => return Err(USAGE.into()),
            other if other.starts_with('-') => {
                return Err(format!("unrecognized argument: {other}"));
            }
            _ if a.prompt.is_none() => a.prompt = Some(arg.clone()),
            other => return Err(format!("one prompt only, not also {other:?}")),
        }
    }
    if a.prompt.is_none() && !a.input {
        return Err("a prompt, or --input".into());
    }
    if a.follow && !a.input {
        return Err("--follow needs --input: claude goes on while it's followed, and only stdin's end can end it".into());
    }
    if a.resume.is_some() && (a.ask_timeout.is_some() || a.ask_default.is_some()) {
        return Err("--ask-timeout and --ask-default are a new session's: a resumed one keeps what it was started with".into());
    }
    Ok(a)
}

/// A task run's start carries its Bot (the chat nests under it) and, on the run's own host, the run itself.
#[derive(Serialize)]
struct TaskRun {
    run: String,
    token: String,
}

#[derive(Serialize)]
struct Start<'a> {
    op: &'static str,
    req: u64,
    prompt: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'a str>,
    mode: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<&'a str>,
    add_dirs: Vec<String>,
    allowed_tools: &'a [String],
    disallowed_tools: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    fork_from: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ask_timeout: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ask_default: Option<&'a str>,
    attach: bool,
    answers: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    spawned_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_run: Option<TaskRun>,
}

#[derive(Serialize)]
struct Attach<'a> {
    op: &'static str,
    req: u64,
    session: &'a str,
    live: bool,
    answers: bool,
}

#[derive(Serialize)]
struct Input<'a> {
    op: &'static str,
    req: u64,
    session: &'a str,
    msg: &'a Value,
}

#[derive(Serialize)]
struct Detach<'a> {
    op: &'static str,
    session: &'a str,
}

/// What the host sends that matters here.
#[derive(Deserialize)]
#[serde(tag = "op")]
enum FromHost {
    #[serde(rename = "error")]
    Refused {
        #[serde(default)]
        req: Option<Value>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "started")]
    Started {
        #[serde(default)]
        req: Option<Value>,
        #[serde(default)]
        session: Value,
        #[serde(default)]
        asks: Vec<Ask>,
    },
    #[serde(rename = "attached")]
    Attached {
        #[serde(default)]
        req: Option<Value>,
        #[serde(default)]
        session: Value,
        #[serde(default)]
        asks: Vec<Ask>,
    },
    #[serde(rename = "exited")]
    Exited {
        #[serde(default)]
        session: Option<String>,
        #[serde(default)]
        code: Value,
    },
    #[serde(rename = "claude")]
    Claude {
        #[serde(default)]
        session: Option<String>,
        #[serde(default)]
        msg: Value,
    },
    #[serde(rename = "hello")]
    Hello {
        #[serde(default)]
        server: Option<HostInfo>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct HostInfo {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct Ask {
    // (Claude Code's, a string or a number: said back to it as it came)
    #[serde(default)]
    request_id: Value,
}

/// Lines out; once nobody reads them (| head -1), none, but the turn's still seen to its end.
struct Out {
    closed: bool,
}

impl Out {
    fn line(&mut self, v: &Value) {
        if self.closed {
            return;
        }
        let mut stdout = std::io::stdout().lock();
        if writeln!(stdout, "{v}")
            .and_then(|()| stdout.flush())
            .is_err()
        {
            self.closed = true;
        }
    }
}

fn from_task(here: bool) -> (Option<String>, Option<TaskRun>) {
    let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let Some(bot) = get("BAUDE_SPAWNED_BY").filter(|b| crate::state::id(&json!(b)).is_some())
    else {
        return (None, None);
    };
    let run = match (here, get("BAUDE_TASK_RUN"), get("BAUDE_TASK_TOKEN")) {
        (true, Some(run), Some(token)) => Some(TaskRun { run, token }),
        _ => None,
    };
    (Some(bot), run)
}

fn absolute(path: &str) -> String {
    let expanded = crate::lookup::tilde(path);
    std::path::absolute(&expanded).map_or(expanded, |p| p.display().to_string())
}

/// The command: its exit code.
pub async fn run(given: &[String]) -> i32 {
    let a = match parse(given) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("baude-oneshot: {e}");
            return 2;
        }
    };
    match go(a).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("baude-oneshot: {e}");
            2
        }
    }
}

async fn go(a: Args) -> std::io::Result<i32> {
    let mut ch = Line::open(a.host.as_deref(), a.member.as_deref()).await?;
    // (hello first: its answer says which host this is, for the first line out)
    ch.put(&json!({"op": "hello", "req": 0})).await?;
    let mut out = Out { closed: false };
    let answers = a.input;
    let left_to_host = a.ask_timeout.is_some() && !a.input;
    let away = a.host.is_some() || a.member.is_some();
    let mut prompt = a.prompt.clone();
    let mut owed: u32 = 0;
    let mut req: u64 = 1;
    if let Some(resume) = &a.resume {
        ch.put(&Attach {
            op: "attach",
            req: 1,
            session: resume,
            live: true,
            answers,
        })
        .await?;
    } else {
        let cwd = a.cwd.as_deref().map(|c| {
            if away || c.starts_with('/') || c.starts_with('~') {
                c.to_owned()
            } else {
                absolute(c)
            }
        });
        let (spawned_by, task_run) = from_task(!away);
        let text = prompt.take().unwrap_or_default();
        owed += u32::from(!text.trim().is_empty());
        ch.put(&Start {
            op: "start",
            req: 1,
            prompt: &text,
            cwd,
            model: a.model.as_deref(),
            effort: a.effort.as_deref(),
            mode: a.mode.as_deref().unwrap_or("default"),
            group: a.group.as_deref(),
            title: a.title.as_deref(),
            system: a.system.as_deref(),
            add_dirs: a
                .add_dirs
                .iter()
                .map(|d| if away { d.clone() } else { absolute(d) })
                .collect(),
            allowed_tools: &a.allow,
            disallowed_tools: &a.deny,
            fork_from: a.fork_from.as_deref(),
            ask_timeout: a.ask_timeout,
            ask_default: a.ask_default.as_deref(),
            attach: true,
            answers,
            spawned_by,
            task_run,
        })
        .await?;
    }
    let mut sid = a.resume.clone();
    let mut host = (None::<String>, None::<String>);
    let mut code: Option<i32> = None;
    let mut stdin = a.input.then(|| BufReader::new(tokio::io::stdin()).lines());
    let mut reading = false;
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(
        baude_wire::constants::PING_S as u64,
    ));
    let deny_msg = |request_id: &Value| {
        json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id,
               "response": {"behavior": "deny", "message": "Nobody was there to ask (baude-oneshot, without --input)."}}})
    };
    let mut lost = true;
    loop {
        let from_stdin = async {
            match stdin.as_mut().filter(|_| reading) {
                Some(lines) => lines.next_line().await,
                None => std::future::pending().await,
            }
        };
        let to_send: Option<Value>;
        tokio::select! {
            got = ch.next() => {
                let Some(text) = got? else { break };
                let Ok(msg) = serde_json::from_str::<FromHost>(&text) else { continue };
                match msg {
                    FromHost::Hello { server: Some(info) } => { host = (info.id, info.name); continue; }
                    FromHost::Refused { req: Some(r), error } if !r.is_null() => {
                        eprintln!("baude-oneshot: {}", error.unwrap_or_else(|| "it refused".into()));
                        code = Some(2);
                        lost = false;
                        break;
                    }
                    FromHost::Started { req: Some(r), session, asks } | FromHost::Attached { req: Some(r), session, asks }
                        if r.as_u64() == Some(1) =>
                    {
                        let event = if a.resume.is_some() { "attached" } else { "started" };
                        if sid.is_none() {
                            sid = session["id"].as_str().map(str::to_owned);
                        }
                        if a.resume.is_some() && matches!(session["state"].as_str(), Some("working" | "waiting")) {
                            owed += 1; // (a turn going on as it's attached: its result's not this one's)
                        }
                        let mut listed = session.clone();
                        listed["id"] = json!(sid);
                        out.line(&json!({"type": "baude", "event": event, "session": listed,
                                         "host": host.1, "host_id": host.0}));
                        let sid_now = sid.clone().unwrap_or_default();
                        if !answers && !left_to_host {
                            for ask in asks {
                                req += 1;
                                ch.put(&Input { op: "input", req, session: &sid_now, msg: &deny_msg(&ask.request_id) }).await?;
                            }
                        }
                        if let Some(p) = prompt.take() {
                            owed += 1;
                            let m = json!({"type": "user", "message": {"role": "user", "content": p},
                                           "parent_tool_use_id": null, "session_id": ""});
                            req += 1;
                            ch.put(&Input { op: "input", req, session: &sid_now, msg: &m }).await?;
                        }
                        reading = a.input;
                        continue;
                    }
                    FromHost::Exited { session, code: c } if session.is_some() && session == sid => {
                        out.line(&json!({"type": "baude", "event": "exited", "code": c}));
                        code = Some(code.unwrap_or(1));
                        lost = false;
                        break;
                    }
                    FromHost::Claude { session, msg: m } if session.is_some() && session == sid => {
                        if m["type"] != "stream_event" || a.partial {
                            out.line(&m);
                        }
                        if m["type"] == "control_request" && m["request"]["subtype"] == "can_use_tool"
                            && !answers && !left_to_host
                        {
                            to_send = Some(deny_msg(&m["request_id"]));
                        } else {
                            to_send = None;
                        }
                        if m["type"] == "result" {
                            owed = owed.saturating_sub(1);
                            if owed == 0 {
                                code = Some(i32::from(m["is_error"] == true));
                                if !a.follow {
                                    lost = false;
                                    break;
                                }
                            }
                        }
                    }
                    _ => continue,
                }
            }
            got = from_stdin => {
                match got? {
                    None => {
                        reading = false;
                        if a.follow { lost = false; break; }
                        continue;
                    }
                    Some(line) if line.trim().is_empty() => continue,
                    Some(line) => match serde_json::from_str::<Value>(line.trim()) {
                        Ok(m) => to_send = Some(m),
                        Err(_) => {
                            eprintln!("baude-oneshot: not JSON: {}", line.chars().take(80).collect::<String>());
                            continue;
                        }
                    },
                }
            }
            _ = ping.tick() => {
                ch.put(&json!({"op": "ping"})).await?;
                continue;
            }
        }
        if let (Some(m), Some(s)) = (to_send, sid.as_deref()) {
            if m["type"] == "user" {
                owed += 1; // (a turn of its own, whose result's waited for)
            }
            req += 1;
            ch.put(&Input {
                op: "input",
                req,
                session: s,
                msg: &m,
            })
            .await?;
        }
    }
    if lost && code.is_none() && !(a.follow && a.input) {
        eprintln!("baude-oneshot: lost the connection to the host before the turn ended");
        code = Some(3);
    }
    if let Some(s) = sid.as_deref() {
        let _ = ch
            .put(&Detach {
                op: "detach",
                session: s,
            })
            .await;
    }
    Ok(code.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn arguments_are_checked_as_baude_oneshot_checks_them() {
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["--follow", "hi"])).is_err());
        assert!(parse(&args(&["--resume", "x", "--ask-timeout", "5", "hi"])).is_err());
        assert!(parse(&args(&["--mode", "nope", "hi"])).is_err());
        let a = parse(&args(&[
            "--add-dir",
            "a",
            "--add-dir",
            "b",
            "--allow",
            "Bash(git:*)",
            "hi",
        ]))
        .unwrap();
        assert_eq!(a.add_dirs, ["a", "b"]);
        assert_eq!(a.prompt.as_deref(), Some("hi"));
        assert!(parse(&args(&["--input"])).is_ok());
    }
}
