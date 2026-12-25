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

use baude_wire::{Message, types as wire};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::{agentmsg::out::RpcId, cli, given::{self, Lenient}, tools::client};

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
    ask_default: Option<wire::StartAskDefault>,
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
                a.ask_default = Some(match value()?.as_str() {
                    "allow" => wire::StartAskDefault::Allow,
                    "deny" => wire::StartAskDefault::Deny,
                    _ => return Err("--ask-default is allow or deny".into()),
                });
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

/// A line of claude's stream-json, or one for it: its own, passed on as it came.
/// (any JSON: what's read of it here is Said)
type Raw = Map<String, Value>;

/// What a line of claude's says that matters here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Said {
    #[serde(rename = "type", deserialize_with = "given::string")]
    kind: Option<String>,
    #[serde(deserialize_with = "given::lenient")]
    request_id: Option<RpcId>,
    request: Lenient<Asked>,
    is_error: Lenient<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Asked {
    #[serde(deserialize_with = "given::string")]
    subtype: Option<String>,
}

impl Said {
    fn of(line: &Raw) -> Self {
        Self::deserialize(line).unwrap_or_default()
    }

    fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }
}

/// A claude event: its line, its fields in the order they came.
#[derive(Deserialize)]
struct Heard {
    msg: Raw,
}

/// start's and attach's answer, as far as it's read here (the host may be of another version).
#[derive(Deserialize)]
struct Begun {
    #[serde(default)]
    session: Lenient<Listed>,
    #[serde(default, deserialize_with = "given::each")]
    asks: Vec<Waiting>,
}

/// The chat as its host lists it: written out as it came.
#[derive(Default, Deserialize, Serialize)]
struct Listed {
    id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    // (the rest of it, unread: any JSON)
    #[serde(flatten)]
    rest: Map<String, Value>,
}

/// A permission it's waiting on.
#[derive(Deserialize)]
struct Waiting {
    // (claude's, a string or a number: said back to it as it came)
    request_id: Option<RpcId>,
}

/// A hello's answer, as far as it's read here.
#[derive(Deserialize)]
struct Met {
    #[serde(default)]
    server: Lenient<Host>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Host {
    #[serde(deserialize_with = "given::string")]
    id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    name: Option<String>,
}

/// What it writes of its own, between claude's lines.
#[derive(Serialize)]
#[serde(tag = "type", rename = "baude")]
struct Told {
    #[serde(flatten)]
    event: Event,
}

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum Event {
    Started(Chat),
    Attached(Chat),
    Exited { code: Option<i64> },
}

#[derive(Serialize)]
struct Chat {
    session: Listed,
    host: Option<String>,
    host_id: Option<String>,
}

/// What it says to claude of its own: a permission denied, or the prompt of a chat carried on.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToClaude {
    ControlResponse { response: Denied },
    User { message: Prompt, parent_tool_use_id: Option<String>, session_id: &'static str },
}

#[derive(Serialize)]
#[serde(tag = "subtype", rename = "success")]
struct Denied {
    request_id: Option<RpcId>,
    response: Denial,
}

#[derive(Serialize)]
#[serde(tag = "behavior", rename = "deny")]
struct Denial {
    message: &'static str,
}

#[derive(Serialize)]
#[serde(tag = "role", rename = "user")]
struct Prompt {
    content: String,
}

impl ToClaude {
    fn deny(request_id: Option<RpcId>) -> Self {
        let message = "Nobody was there to ask (baude-oneshot, without --input).";
        Self::ControlResponse { response: Denied { request_id, response: Denial { message } } }
    }

    fn prompt(content: String) -> Self {
        Self::User { message: Prompt { content }, parent_tool_use_id: None, session_id: "" }
    }
}

/// msg for the chat's claude.
fn input(req: i64, session: &str, msg: &impl Serialize) -> std::io::Result<wire::Input> {
    // (a line of claude's stream-json, any JSON to the wire)
    let msg = serde_json::from_slice(&serde_json::to_vec(msg)?)?;
    Ok(wire::Input { req: Some(Some(req.into())), session: session.to_owned(), msg: Some(msg), ..Default::default() })
}

/// Lines out; once nobody reads them (| head -1), none, but the turn's still seen to its end.
struct Out {
    closed: bool,
}

impl Out {
    fn line(&mut self, v: &impl Serialize) {
        if self.closed {
            return;
        }
        let line = serde_json::to_string(v).unwrap_or_default();
        let mut stdout = std::io::stdout().lock();
        if writeln!(stdout, "{line}")
            .and_then(|()| stdout.flush())
            .is_err()
        {
            self.closed = true;
        }
    }
}

fn from_task(here: bool) -> (Option<String>, Option<wire::StartTaskRun>) {
    let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let Some(bot) = get("BAUDE_SPAWNED_BY").filter(|b| crate::state::is_id(b))
    else {
        return (None, None);
    };
    let run = match (here, get("BAUDE_TASK_RUN"), get("BAUDE_TASK_TOKEN")) {
        (true, Some(run), Some(token)) => Some(wire::StartTaskRun { run, token }),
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
    let mut ch = cli::Line::open(a.host.as_deref(), a.member.as_deref()).await?;
    // (hello first: its answer says which host this is, for the first line out)
    ch.put(&wire::Hello { req: Some(Some(0.into())), ..Default::default() }).await?;
    let mut out = Out { closed: false };
    let answers = a.input;
    let left_to_host = a.ask_timeout.is_some() && !a.input;
    let away = a.host.is_some() || a.member.is_some();
    let mut prompt = a.prompt.clone();
    let mut owed: u32 = 0;
    let mut req: i64 = 1;
    if let Some(resume) = &a.resume {
        ch.put(&wire::Attach {
            req: Some(Some(1.into())),
            session: resume.clone(),
            live: Some(true),
            answers: Some(answers),
            ..Default::default()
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
        let folders = a.add_dirs.iter().map(|d| if away { d.clone() } else { absolute(d) }).collect();
        ch.put(&wire::Start {
            req: Some(Some(1.into())),
            prompt: Some(text),
            cwd,
            model: a.model.clone().map(Some),
            effort: a.effort.clone().map(Some),
            mode: Some(Some(a.mode.clone().unwrap_or_else(|| "default".into()))),
            group: a.group.clone().map(Some),
            title: a.title.clone().map(Some),
            system: a.system.clone(),
            add_dirs: Some(folders),
            allowed_tools: Some(a.allow.clone()),
            disallowed_tools: Some(a.deny.clone()),
            fork_from: a.fork_from.clone(),
            ask_timeout: a.ask_timeout.and_then(serde_json::Number::from_f64),
            ask_default: a.ask_default.clone(),
            attach: Some(true),
            answers: Some(answers),
            spawned_by,
            task_run,
            ..Default::default()
        })
        .await?;
    }
    let mut sid = a.resume.clone();
    let mut host = Host::default();
    let mut code: Option<i32> = None;
    let mut stdin = a.input.then(|| BufReader::new(tokio::io::stdin()).lines());
    let mut reading = false;
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(
        baude_wire::constants::PING_S as u64,
    ));
    let mut lost = true;
    loop {
        let from_stdin = async {
            match stdin.as_mut().filter(|_| reading) {
                Some(lines) => lines.next_line().await,
                None => std::future::pending().await,
            }
        };
        let to_send: Raw;
        tokio::select! {
            got = ch.next() => {
                let Some(text) = got? else { break };
                let Some(msg) = serde_json::from_str(&text).ok().and_then(client::Line::of) else { continue };
                if msg.is(wire::HelloReply::OP) {
                    if let Ok(met) = msg.as_::<Met>() {
                        host = met.server.0;
                    }
                    continue;
                }
                if let (Some(refused), Some(_)) = (msg.error(), msg.head.req) {
                    let said = Some(refused.error).filter(|e| !e.is_empty());
                    eprintln!("baude-oneshot: {}", said.unwrap_or_else(|| "it refused".into()));
                    code = Some(2);
                    lost = false;
                    break;
                }
                if (msg.is(wire::Started::OP) || msg.is(wire::Attached::OP)) && msg.head.req == Some(1) {
                    let Ok(Begun { session: Lenient(mut session), asks }) = msg.as_::<Begun>() else { continue };
                    if sid.is_none() {
                        sid = session.id.clone();
                    }
                    if a.resume.is_some() && matches!(session.state.as_deref(), Some("working" | "waiting")) {
                        owed += 1; // (a turn going on as it's attached: its result's not this one's)
                    }
                    session.id = sid.clone();
                    let chat = Chat { session, host: host.name.clone(), host_id: host.id.clone() };
                    out.line(&Told { event: if a.resume.is_some() { Event::Attached(chat) } else { Event::Started(chat) } });
                    let sid_now = sid.clone().unwrap_or_default();
                    if !answers && !left_to_host {
                        for ask in asks {
                            req += 1;
                            ch.put(&input(req, &sid_now, &ToClaude::deny(ask.request_id))?).await?;
                        }
                    }
                    if let Some(p) = prompt.take() {
                        owed += 1;
                        req += 1;
                        ch.put(&input(req, &sid_now, &ToClaude::prompt(p))?).await?;
                    }
                    reading = a.input;
                    continue;
                }
                if msg.head.session.is_none() || msg.head.session != sid {
                    continue;
                }
                if msg.is(wire::Exited::OP) {
                    let gone = msg.msg::<wire::Exited>().and_then(|e| e.code.flatten()?.as_i64());
                    out.line(&Told { event: Event::Exited { code: gone } });
                    code = Some(code.unwrap_or(1));
                    lost = false;
                    break;
                }
                let Some(m) = msg.is(wire::Claude::OP).then(|| msg.as_::<Heard>().ok()).flatten().map(|h| h.msg) else { continue };
                let said = Said::of(&m);
                if !said.is("stream_event") || a.partial {
                    out.line(&m);
                }
                if said.is("result") {
                    owed = owed.saturating_sub(1);
                    if owed == 0 {
                        code = Some(i32::from(said.is_error.0));
                        if !a.follow {
                            lost = false;
                            break;
                        }
                    }
                }
                let asks = said.is("control_request") && said.request.0.subtype.as_deref() == Some("can_use_tool");
                if let (true, Some(sid)) = (asks && !answers && !left_to_host, sid.as_deref()) {
                    req += 1;
                    ch.put(&input(req, sid, &ToClaude::deny(said.request_id))?).await?;
                }
                continue;
            }
            got = from_stdin => {
                match got? {
                    None => {
                        reading = false;
                        if a.follow { lost = false; break; }
                        continue;
                    }
                    Some(line) if line.trim().is_empty() => continue,
                    Some(line) => match serde_json::from_str::<Raw>(line.trim()) {
                        Ok(m) => to_send = m,
                        Err(_) => {
                            eprintln!("baude-oneshot: not a JSON object: {}", line.chars().take(80).collect::<String>());
                            continue;
                        }
                    },
                }
            }
            _ = ping.tick() => {
                ch.put(&wire::Ping::default()).await?;
                continue;
            }
        }
        if let Some(sid) = sid.as_deref() {
            if Said::of(&to_send).is("user") {
                owed += 1; // (a turn of its own, whose result's waited for)
            }
            req += 1;
            ch.put(&input(req, sid, &to_send)?).await?;
        }
    }
    if lost && code.is_none() && !(a.follow && a.input) {
        eprintln!("baude-oneshot: lost the connection to the host before the turn ended");
        code = Some(3);
    }
    if let Some(session) = sid {
        let _ = ch.put(&wire::Detach { session, ..Default::default() }).await;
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
