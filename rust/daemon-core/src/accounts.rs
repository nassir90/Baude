//! This host's subscription accounts for a head anywhere in the mesh (the accounts op: Python's hostaccounts), claude
//! auth login run here for a head elsewhere (login, login_code: hostlogin), and a chat's sign-in (ChatLogin), kept by
//! the host and told every head attached to it. The store itself is baude-accounts' (profiles.sqlite). Each request
//! runs on a blocking task of its own (claude and codex are run for some), its answer sent on its connection.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use baude_accounts::{self as store, Error as StoreError, Limit};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    server::{Host, Sender, Server},
    state::{now, os_text, read_json, write_json},
    wording,
};

/// Usage reads kept this long (clients asking every 30 s share one); one that said nothing retried after USAGE_MISS.
const USAGE_CACHE: Duration = Duration::from_secs(25);
const USAGE_MISS: Duration = Duration::from_secs(5);
const PROMPT: &str = "Paste code here if prompted > ";
const SEEN_FILE: &str = "usage_seen.json";

pub(crate) static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[A-Za-z]").unwrap()
});
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://\S+").unwrap());
static DEVICE_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z0-9]{3,}(?:-[A-Z0-9]{3,})+$").unwrap());

/// The environment a claude is run with: the host's, less what a host session of Claude Code's own gives its children.
pub(crate) fn claude_env() -> BTreeMap<String, String> {
    const HOST_SESSION_ENV: [&str; 22] = [
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_HOST_SESSION_ID",
        "CLAUDE_CODE_CHILD_SESSION",
        "CLAUDE_CODE_MESSAGING_SOCKET",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        "CLAUDE_PID",
        "CLAUDE_CODE_DESKTOP_APP_VERSION",
        "CLAUDE_CODE_SESSION_ATTENDED",
        "CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH",
        "CLAUDE_CODE_HOST_AUTH_REFRESH_TIMEOUT_MS",
        "CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH",
        "CLAUDE_CODE_SDK_HAS_SESSIONS_OAUTH_REFRESH",
        "CLAUDE_CODE_OAUTH_SCOPES",
        "CLAUDE_CODE_ACCOUNT_UUID",
        "CLAUDE_CODE_ORGANIZATION_UUID",
        "CLAUDE_CODE_USER_EMAIL",
        "CLAUDE_CODE_EXECPATH",
        "CLAUDE_EFFORT",
        "CLAUDE_CODE_SIMPLE",
        "CLAUDE_CODE_SSE_PORT",
    ];
    env::vars()
        .filter(|(k, _)| !HOST_SESSION_ENV[..21].contains(&k.as_str()))
        .collect()
}

fn claude_cli() -> Option<PathBuf> {
    crate::agent::claude()
}

/// A store error as Python's str(ValueError or OSError) says it.
pub(crate) fn said(e: &StoreError) -> String {
    match e {
        StoreError::Say(key) => wording::say(key, &[]),
        StoreError::Os(e) => os_text(e, None),
        StoreError::Sql(e) => e.to_string(),
    }
}

// ---- a chat's sign-in (ChatLogin), kept by the host

/// A chat's sign-in as the host keeps it (Python's Session.login, login_before, signing, login_turns, login_heard).
#[derive(Default)]
pub(crate) struct ChatLogin {
    pub login: Value,
    before: Value,
    signing: BTreeSet<(&'static str, u64)>,
    turns: u64,
    heard: bool,
}

/// A sign-in run on a connection (claude auth login, codex login): its stdin, its process, and its callback port.
pub(crate) struct Running {
    stdin: Option<std::sync::mpsc::Sender<String>>,
    pid: u32,
    done: Arc<AtomicBool>,
    pub port: Option<u16>,
}

impl Running {
    fn live(&self) -> bool {
        !self.done.load(Ordering::SeqCst)
    }

    fn terminate(&self) {
        if self.live() {
            crate::platform::terminate_pid(self.pid);
        }
    }
}

fn shown(server: &Server, conn: u64, login: &Value) -> Value {
    if login.is_null() || login["who"].is_null() || server.allowed(conn, "subscriptions_read", None)
    {
        return login.clone();
    }
    let mut out = login.clone();
    out["who"] = Value::Null;
    out
}

/// A chat's sign-in now: kept, and told every head attached to it, if it changed.
fn tell(server: &mut Server, sid: &str, login: Value) {
    let entry = server.setup.chat_logins.entry(sid.to_owned()).or_default();
    if entry.login == login {
        return;
    }
    entry.login = login.clone();
    let viewers: Vec<u64> = server
        .sessions
        .get(sid)
        .map(|s| s.viewers.keys().copied().collect())
        .unwrap_or_default();
    for conn in viewers {
        let shown = shown(server, conn, &login);
        server.send(
            conn,
            json!({"op": "login_state", "session": sid, "login": shown}),
        );
    }
}

/// A chat's sign-in as attach's answer tells a head attaching (one that finished isn't news).
pub(crate) fn attached(server: &Server, conn: u64, sid: &str) -> Value {
    let login = server
        .setup
        .chat_logins
        .get(sid)
        .map(|c| &c.login)
        .unwrap_or(&Value::Null);
    if login["state"] == "signed_in" {
        return Value::Null;
    }
    shown(server, conn, login)
}

fn chat_of(server: &Server, conn: u64, msg: &Value) -> Option<String> {
    let sid = msg["session"].as_str().filter(|s| !s.is_empty())?;
    let s = server.sessions.get(sid)?;
    server
        .allowed(conn, "manage_read", Some(s))
        .then(|| sid.to_owned())
}

fn began(server: &mut Server, sid: Option<&str>, key: (&'static str, u64)) {
    let Some(sid) = sid.filter(|s| server.sessions.contains_key(*s)) else {
        return;
    };
    let c = server.setup.chat_logins.entry(sid.to_owned()).or_default();
    if c.signing.is_empty() {
        c.before = if c.login["state"] != "signing_in" {
            c.login.clone()
        } else {
            Value::Null
        };
    }
    c.signing.insert(key);
    let mut login = if c.before.is_object() {
        c.before.clone()
    } else {
        json!({"expired": false, "reason": null})
    };
    login["state"] = json!("signing_in");
    login["who"] = Value::Null;
    tell(server, sid, login);
}

fn ended(
    server: &mut Server,
    sid: Option<&str>,
    key: (&'static str, u64),
    who: Value,
    why: Option<String>,
    signed_in: bool,
) {
    let Some(sid) = sid.filter(|s| server.sessions.contains_key(*s)) else {
        return;
    };
    let c = server.setup.chat_logins.entry(sid.to_owned()).or_default();
    if c.signing.contains(&key) && c.signing.len() > 1 {
        c.login = Value::Null;
    }
    c.signing.remove(&key);
    if signed_in {
        c.before = json!({"state": "signed_in", "expired": false, "reason": null, "who": who});
        let before = c.before.clone();
        return tell(server, sid, before);
    }
    if !c.signing.is_empty() {
        let login = if c.before["state"] == "signed_in" {
            c.before.clone()
        } else {
            let mut l = if c.before.is_object() {
                c.before.clone()
            } else {
                json!({"expired": false, "reason": null})
            };
            l["state"] = json!("signing_in");
            l["who"] = Value::Null;
            l
        };
        return tell(server, sid, login);
    }
    let before = std::mem::take(&mut c.before);
    let login = match why {
        Some(why) => json!({"state": "failed", "expired": false, "reason": why, "who": null}),
        None => before,
    };
    tell(server, sid, login);
}

static NEEDS_LOGIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)Please run /login|\brun /login\b|claude (?:auth )?login|claude setup-token|Invalid API key|",
        r"OAuth token (?:has )?(?:expired|revoked)|\b(?:not|n't) (?:logged|signed) in|authentication_(?:error|failed)|",
        r"Failed to authenticate|API Error: 401\b|",
        r"\b(?:login|sign-in|session|token|credentials?)\b[^.\n]{0,40}\b(?:expired|time limit|cannot be renewed|revoked)|",
        r"\b(?:log|sign) in again"
    ))
    .unwrap()
});
static EXPIRED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:expired|time limit|cannot be renewed|can't be renewed)\b").unwrap()
});

fn needs_login(text: &str) -> bool {
    !text.is_empty() && NEEDS_LOGIN.is_match(text)
}

/// The error of a message of claude's that signing in again would fix, or None (hostlogin.login_error).
fn login_error(msg: &Value) -> Option<String> {
    if msg["type"] == "result" {
        let text = msg["result"].as_str().unwrap_or_default();
        return (msg["is_error"] == true && needs_login(text)).then(|| text.to_owned());
    }
    if msg["type"] != "assistant" || crate::state::truthy(&msg["parent_tool_use_id"]) {
        return None;
    }
    let m = &msg["message"];
    let api = crate::state::truthy(&msg["isApiErrorMessage"])
        || crate::state::truthy(&msg["is_api_error_message"])
        || m["model"] == "<synthetic>"
        || msg["error"] == "authentication_failed";
    if !api {
        return None;
    }
    let text: String = m["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "text")
        .filter_map(|c| c["text"].as_str())
        .collect::<String>()
        .trim()
        .to_owned();
    if msg["error"] == "authentication_failed" || needs_login(&text) {
        if text.is_empty() {
            return msg["error"].as_str().map(str::to_owned);
        }
        return Some(text);
    }
    None
}

/// A sign-in error as its card says why: its first sentence.
fn reason(text: &str) -> String {
    let text = ESCAPES.replace_all(text, "");
    let text = text.trim();
    let mut end = text.len();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (i, (at, c)) in chars.iter().enumerate() {
        if ".!?".contains(*c) && chars.get(i + 1).is_some_and(|(_, n)| n.is_whitespace()) {
            end = at + c.len_utf8();
            break;
        }
    }
    text[..end].chars().take(200).collect()
}

fn asked(error: &str, turn: u64) -> Value {
    let reason = reason(error);
    json!({"state": "needed", "expired": EXPIRED.is_match(error),
           "reason": if reason.is_empty() { Value::Null } else { json!(reason) }, "who": null, "turn": turn})
}

/// What a chat's claude said, as it moves the chat's sign-in (hostlogin.heard): a reply or result saying it failed
/// for want of signing in makes it needed; a turn that ends well ends it.
pub(crate) fn heard(server: &mut Server, sid: &str, msg: &Value) {
    if !(msg["type"] == "assistant" || msg["type"] == "result")
        || crate::state::truthy(&msg["parent_tool_use_id"])
    {
        return;
    }
    let error = login_error(msg);
    let c = server.setup.chat_logins.entry(sid.to_owned()).or_default();
    if let Some(error) = error {
        if !c.heard {
            c.turns += 1;
            c.heard = true;
        }
        let login = asked(&error, c.turns);
        if !c.signing.is_empty() {
            c.before = login;
        } else {
            tell(server, sid, login);
        }
    } else if msg["type"] == "result" && msg["is_error"] != true && c.signing.is_empty() {
        c.before = Value::Null;
        tell(server, sid, Value::Null);
    }
    if msg["type"] == "result"
        && let Some(c) = server.setup.chat_logins.get_mut(sid)
    {
        c.heard = false;
    }
}

// ---- running a sign-in's program

/// cmd started with its stdout and stderr on one pipe (Python's stderr=STDOUT), and that pipe's reading end.
fn spawn_merged(cmd: &mut Command, stdin: bool) -> std::io::Result<(Child, std::io::PipeReader)> {
    let (read, write) = std::io::pipe()?;
    let write2 = write.try_clone()?;
    cmd.stdout(Stdio::from(write)).stderr(Stdio::from(write2));
    cmd.stdin(if stdin { Stdio::piped() } else { Stdio::null() });
    let child = cmd.spawn()?;
    cmd.stdout(Stdio::null()).stderr(Stdio::null()); // (the Command's write ends closed here)
    Ok((child, read))
}

/// Lines as Python's text mode reads them (universal newlines), each without its line break.
fn lines(reader: impl Read, mut each: impl FnMut(String)) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&buf).replace("\r\n", "\n");
        let text = text.strip_suffix('\n').unwrap_or(&text);
        for part in text.split('\r') {
            each(part.to_owned());
        }
    }
}

/// A process's exit code as Python's returncode says it (-N for signal N).
fn returncode(status: std::process::ExitStatus) -> i64 {
    i64::from(crate::platform::exit_code(status).unwrap_or(0))
}

/// A started program's stdin fed from a channel, its process watched: (the Running, what ends it).
fn running(child: &mut Child, done: &Arc<AtomicBool>) -> Running {
    let stdin = child.stdin.take().map(|mut pipe| {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in rx {
                if pipe
                    .write_all(line.as_bytes())
                    .and_then(|_| pipe.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        tx
    });
    Running {
        stdin,
        pid: child.id(),
        done: done.clone(),
        port: None,
    }
}

/// claude auth status --json, or {} (it failed).
fn auth_status(exe: &Path, env: &BTreeMap<String, String>) -> Value {
    let out = Command::new(exe)
        .args(["auth", "status", "--json"])
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    out.ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_else(|| json!({}))
}

fn signed_in_as(status: &Value) -> Value {
    if !crate::state::truthy(&status["loggedIn"]) {
        return Value::Null;
    }
    let who = [&status["email"], &status["authMethod"]]
        .into_iter()
        .find_map(|v| crate::state::text(v))
        .unwrap_or("your account");
    let extra: Vec<&str> = [&status["orgName"], &status["subscriptionType"]]
        .into_iter()
        .filter_map(crate::state::text)
        .collect();
    if extra.is_empty() {
        json!(who)
    } else {
        json!(format!("{who} ({})", extra.join(" · ")))
    }
}

fn no_browser(env: &mut BTreeMap<String, String>) {
    env.insert("BROWSER".into(), "true".into());
}

// ---- the login and login_code ops (hostlogin)

pub(crate) fn login(host: &Host, server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    use crate::server::{error, reply};
    let key = ("login", conn);
    if server.setup.running.get(&key).is_some_and(Running::live) {
        return Some(error(msg, "this connection runs a sign-in already"));
    }
    let sid = chat_of(server, conn, msg);
    if let Some(dep) = crate::deps::missing("claude") {
        let why = crate::deps::say(&dep, "report.claude");
        ended(
            server,
            sid.as_deref(),
            key,
            Value::Null,
            Some(why.clone()),
            false,
        );
        return Some(reply(msg, "login_end", json!({"code": null, "why": why})));
    }
    let exe = claude_cli().unwrap_or_else(|| PathBuf::from("claude"));
    let mut env = claude_env();
    no_browser(&mut env);
    let args: Vec<String> = msg["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str().map(str::to_owned))
        .collect();
    let mut cmd = Command::new(&exe);
    cmd.args(["auth", "login"])
        .args(&args)
        .env_clear()
        .envs(&env);
    let (mut child, out) = match spawn_merged(&mut cmd, true) {
        Ok(x) => x,
        Err(e) => {
            let why = format!("couldn't start claude: {}", os_text(&e, Some(&exe)));
            ended(
                server,
                sid.as_deref(),
                key,
                Value::Null,
                Some(why.clone()),
                false,
            );
            return Some(reply(msg, "login_end", json!({"code": null, "why": why})));
        }
    };
    let done = Arc::new(AtomicBool::new(false));
    server.setup.running.insert(key, running(&mut child, &done));
    eprintln!("baude-server: claude auth login started for a head elsewhere");
    began(server, sid.as_deref(), key);
    let (host, msg, tx) = (
        host.clone(),
        msg.clone(),
        server.connections[&conn].tx.clone(),
    );
    std::thread::spawn(move || {
        let mut said_lines: Vec<String> = vec![];
        lines(out, |line| {
            let _ = tx.send(reply(&msg, "login_said", json!({"line": line})));
            let text = ESCAPES.replace_all(&line, "").replace(PROMPT, "");
            let text = text.trim();
            if !text.is_empty()
                && !text.starts_with("Opening browser")
                && !text.contains("https://")
            {
                said_lines.push(text.to_owned());
            }
        });
        let code = child.wait().map(returncode).unwrap_or(-1);
        done.store(true, Ordering::SeqCst);
        let who = if code == 0 {
            signed_in_as(&auth_status(&exe, &env))
        } else {
            Value::Null
        };
        let _ = tx.send(reply(&msg, "login_end", json!({"code": code, "who": who})));
        let mut server = host.lock().unwrap();
        let gone = !server.connections.contains_key(&conn);
        if code == 0 {
            return ended(&mut server, sid.as_deref(), key, who, None, true);
        }
        let cancelled = code == -15 || code == 130 || gone;
        let why = (!cancelled).then(|| {
            said_lines
                .iter()
                .rev()
                .find(|x| {
                    let l = x.to_lowercase();
                    l.starts_with("login failed") || l.starts_with("error")
                })
                .or(said_lines.last())
                .cloned()
                .unwrap_or_else(|| format!("claude auth login ended ({code})"))
        });
        ended(&mut server, sid.as_deref(), key, Value::Null, why, false);
    });
    None
}

pub(crate) fn login_code(server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    if let Some(r) = server
        .setup
        .running
        .get(&("login", conn))
        .filter(|r| r.live())
        && let (Some(stdin), Some(code)) = (&r.stdin, msg["code"].as_str())
    {
        let _ = stdin.send(format!("{}\n", code.trim()));
    }
    None
}

/// The connection's gone: its sign-ins with it.
pub(crate) fn connection_gone(server: &mut Server, conn: u64) {
    for kind in ["login", "accounts"] {
        if let Some(r) = server.setup.running.remove(&(kind, conn)) {
            r.terminate();
        }
    }
}

// ---- usage, kept

struct UsageKept {
    read: BTreeMap<String, (Instant, Vec<Limit>, f64)>,
    miss: BTreeMap<String, Instant>,
}

static USAGE: Mutex<UsageKept> = Mutex::new(UsageKept {
    read: BTreeMap::new(),
    miss: BTreeMap::new(),
});
static USAGE_ONE: LazyLock<BTreeMap<&'static str, Mutex<()>>> = LazyLock::new(|| {
    store::PROVIDERS
        .iter()
        .map(|p| (*p, Mutex::new(())))
        .collect()
});

fn forget_usage(key: &str) {
    let mut kept = USAGE.lock().unwrap();
    kept.read.remove(key);
    kept.miss.remove(key);
}

/// Each subscription's last read limits and when they were read.
pub(crate) fn last_usage() -> BTreeMap<String, (f64, Vec<Limit>)> {
    USAGE
        .lock()
        .unwrap()
        .read
        .iter()
        .filter(|(_, k)| !k.1.is_empty())
        .map(|(key, k)| (key.clone(), (k.2, k.1.clone())))
        .collect()
}

/// A subscription's limits as its provider reads them, one read per USAGE_CACHE, one at a time per provider.
fn plan_usage(profile: &str, provider: &str) -> Result<Option<Vec<Limit>>, StoreError> {
    let provider = if profile.is_empty() {
        provider.to_owned()
    } else {
        store::account(profile)
            .and_then(|a| a["provider"].as_str().map(str::to_owned))
            .unwrap_or_else(|| provider.to_owned())
    };
    let key = store::usage_key(&provider, profile);
    {
        let kept = USAGE.lock().unwrap();
        if let Some(k) = kept.read.get(&key)
            && !k.1.is_empty()
            && k.0.elapsed() < USAGE_CACHE
        {
            return Ok(Some(k.1.clone()));
        }
        if kept
            .miss
            .get(&key)
            .is_some_and(|m| m.elapsed() < USAGE_MISS)
        {
            return Ok(None);
        }
    }
    let limits = {
        let _one = USAGE_ONE[provider.as_str()].lock().unwrap();
        match provider.as_str() {
            "codex" => crate::providers::codex_usage(profile)?,
            "antigravity" => crate::providers::antigravity_limits(profile),
            _ => claude_plan_usage(profile)?,
        }
    };
    let mut kept = USAGE.lock().unwrap();
    match &limits {
        Some(l) if !l.is_empty() => {
            kept.read
                .insert(key.clone(), (Instant::now(), l.clone(), now()));
            kept.miss.remove(&key);
        }
        _ => {
            kept.miss.insert(key, Instant::now());
        }
    }
    Ok(limits.filter(|l| !l.is_empty()))
}

/// The subscription's limits as Claude Code's get_usage says them without a turn; None where it can't say.
fn claude_plan_usage(profile: &str) -> Result<Option<Vec<Limit>>, StoreError> {
    if !profile.is_empty() && store::account(profile).is_none_or(|a| a["kind"] != "folder") {
        return Ok(None);
    }
    let launch = store::claude_launch(&claude_env(), profile)?;
    let exe = claude_cli().unwrap_or_else(|| PathBuf::from("claude"));
    let cwd = tempfile_dir()?;
    let request = json!({"type": "control_request", "request_id": "usage",
                         "request": {"subtype": "get_usage", "skip_behaviors": true}});
    let mut child = Command::new(&exe)
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ])
        .current_dir(&cwd)
        .env_clear()
        .envs(&launch.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(StoreError::Os);
    let result = (|| -> Result<Option<Vec<Limit>>, StoreError> {
        let mut child = std::mem::replace(&mut child, Err(StoreError::Say("")))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(format!("{request}\n").as_bytes());
        }
        let out = wait_output(child, Duration::from_secs(25))?;
        for line in String::from_utf8_lossy(&out).lines() {
            let Ok(record) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let reply = &record["response"];
            if reply.is_object() && reply["request_id"] == "usage" {
                let found: Vec<Limit> = reply["response"]["rate_limits"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(name, w)| {
                        let used = w.get("utilization").filter(|u| u.is_number())?.as_f64()?;
                        Some((name.clone(), used, store::reset_time(&w["resets_at"])))
                    })
                    .collect();
                return Ok((!found.is_empty()).then_some(found));
            }
        }
        Ok(None)
    })();
    let _ = fs::remove_dir_all(&cwd);
    result
}

fn tempfile_dir() -> std::io::Result<PathBuf> {
    let dir = env::temp_dir().join(format!("baude-usage-{}", crate::state::new_id()));
    fs::create_dir(&dir)?;
    Ok(dir)
}

/// A child's stdout, waited for till timeout (then killed: Python's TimeoutExpired, an error).
pub(crate) fn wait_output(mut child: Child, timeout: Duration) -> Result<Vec<u8>, StoreError> {
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = std::io::Read::read_to_end(s, &mut out);
        }
        out
    });
    let until = Instant::now() + timeout;
    loop {
        if child.try_wait().map_err(StoreError::Os)?.is_some() {
            break;
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(StoreError::Os(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            )));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(reader.join().unwrap_or_default())
}

fn limits_json(limits: &[Limit]) -> Value {
    Value::Array(
        limits
            .iter()
            .map(|(name, percent, resets)| {
                let words = name.replace('_', " ");
                let mut cap = words.to_lowercase();
                if let Some(first) = cap.get(..1) {
                    cap = first.to_uppercase() + &cap[1..];
                }
                let mut out = json!({"name": cap, "key": name, "percent": round1(*percent)});
                if let Some(r) = resets {
                    out["resets"] = json!(r);
                }
                out
            })
            .collect(),
    )
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

// ---- usage_seen.json: each subscription's limits as its chats' turns said them

fn seen_file(dir: &Path) -> Map<String, Value> {
    read_json(&dir.join(SEEN_FILE))
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

static SEEN_GUARD: Mutex<()> = Mutex::new(());

fn update_seen(
    dir: &Path,
    key: &str,
    change: impl FnOnce(Map<String, Value>) -> Option<Map<String, Value>>,
) {
    let _guard = SEEN_GUARD.lock().unwrap();
    let mut kept = seen_file(dir);
    let mine = kept
        .get(key)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    match change(mine) {
        None if !kept.contains_key(key) => return,
        None => {
            kept.shift_remove(key);
        }
        Some(m) => {
            kept.insert(key.to_owned(), Value::Object(m));
        }
    }
    let _ = write_json(&dir.join(SEEN_FILE), &Value::Object(kept));
}

/// A claude chat's rate_limit_event kept for usage key key; whether it says the subscription's exhausted.
pub(crate) fn note_limits(dir: &Path, key: &str, info: &Value) -> bool {
    if !info.is_object() {
        return false;
    }
    let kind = info["rateLimitType"].as_str();
    let spent = info["status"] == "rejected" && !kind.is_some_and(|k| k.starts_with("seven_day_"))
        || info["isUsingOverage"] == true
        || info["overageInUse"] == true;
    let mut found = Map::new();
    let mut windows: Vec<(String, &Value)> = info["unifiedWindows"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v))
        .collect();
    if let Some(k) = kind {
        windows.push((k.to_owned(), info));
    }
    for (name, window) in windows {
        if name.contains("overage") || !window.is_object() {
            continue;
        }
        let Some(used) = window
            .get("utilization")
            .filter(|u| u.is_number())
            .and_then(Value::as_f64)
        else {
            continue;
        };
        if found.contains_key(&name) {
            continue;
        }
        let mut w = json!({"percent": round1(used * 100.0)});
        if let Some(r) = store::reset_time(&window["resetsAt"]) {
            w["resets"] = json!(r);
        }
        found.insert(name, w);
    }
    if found.is_empty() {
        return spent;
    }
    let at = now();
    update_seen(dir, key, |mut mine| {
        for (name, mut w) in found {
            w["seen"] = json!(at);
            mine.insert(name, w);
        }
        Some(mine)
    });
    spent
}

fn note_quota(dir: &Path, key: &str, limits: &[Limit]) {
    if limits.is_empty() {
        return;
    }
    let at = now();
    let found: Map<String, Value> = limits
        .iter()
        .map(|(name, percent, resets)| {
            let mut w = json!({"percent": round1(*percent)});
            if let Some(r) = resets {
                w["resets"] = json!(r);
            }
            w["seen"] = json!(at);
            (name.clone(), w)
        })
        .collect();
    update_seen(dir, key, |_| Some(found));
}

fn forget_seen_limits(dir: &Path, key: &str) {
    update_seen(dir, key, |_| None);
}

/// A subscription's limits as its chats' turns last said them, and when the latest was seen.
pub(crate) fn seen_limits(dir: &Path, key: &str) -> Option<(Vec<Limit>, f64)> {
    let mine = seen_file(dir).get(key)?.as_object()?.clone();
    if mine.is_empty() {
        return None;
    }
    const ORDER: [&str; 6] = [
        "five_hour",
        "seven_day",
        "gemini_5_hour",
        "gemini_7_day",
        "claude_gpt_5_hour",
        "claude_gpt_7_day",
    ];
    let mut names: Vec<&String> = mine.keys().collect();
    names.sort_by_key(|n| {
        (
            ORDER.iter().position(|o| o == n).unwrap_or(ORDER.len()),
            n.to_string(),
        )
    });
    let at = now();
    let limits = names
        .iter()
        .map(|name| {
            let w = &mine[*name];
            let resets = w["resets"].as_f64();
            let gone = resets.is_some_and(|r| r <= at);
            (
                (*name).clone(),
                if gone {
                    0.0
                } else {
                    w["percent"].as_f64().unwrap_or(0.0)
                },
                if gone { None } else { resets },
            )
        })
        .collect();
    let latest = mine
        .values()
        .filter_map(|w| w["seen"].as_f64())
        .reduce(f64::max)
        .unwrap_or(0.0);
    Some((limits, latest))
}

// ---- the accounts op (hostaccounts)

/// What every answer but a sign-in's lines carries: the accounts and defaults as they are, and the rest.
fn state(host: &Host) -> Value {
    let mut missing = Map::new();
    if let Some(dep) = crate::deps::missing("codex") {
        missing.insert("codex".into(), dep);
    }
    if let Some(dep) = crate::deps::missing("antigravity") {
        missing.insert("antigravity".into(), dep);
    }
    let ag_cli =
        !missing.contains_key("antigravity") && crate::providers::antigravity_cli_signed_in(host);
    let ag_pending =
        !missing.contains_key("antigravity") && crate::providers::antigravity_cli_pending(host);
    let last: Map<String, Value> = last_usage()
        .into_iter()
        .map(|(k, (read, limits))| {
            (
                k,
                json!({"read": read.round_ties_even() as i64, "usage": limits_json(&limits)}),
            )
        })
        .collect();
    let switches = store::switches();
    let listing = store::listing();
    let mut ag_keys: Vec<String> = vec![];
    if ag_cli {
        ag_keys.push(store::ANTIGRAVITY_CLI.into());
    }
    ag_keys.extend(
        listing
            .iter()
            .filter(|a| a["provider"] == "antigravity")
            .filter_map(|a| a["id"].as_str().map(str::to_owned)),
    );
    let ag_usage: Map<String, Value> = ag_keys
        .into_iter()
        .filter_map(|key| {
            let profile = if key == store::ANTIGRAVITY_CLI {
                ""
            } else {
                key.as_str()
            };
            store::antigravity_usage(profile).map(|found| (key.clone(), found))
        })
        .collect();
    let auto_resume: Vec<String> = store::auto_resume().into_iter().collect();
    json!({"accounts": listing, "defaults": store::defaults(), "claude_cli": claude_cli().is_some(),
           "antigravity_cli": ag_cli, "antigravity_cli_pending": ag_pending, "missing": missing,
           "last_usage": last, "codex_usage": true, "antigravity_usage": ag_usage,
           "disabled": switches.iter().filter(|(_, s)| s.0).map(|(k, _)| k).collect::<Vec<_>>(),
           "auto_disable": switches.iter().filter(|(_, s)| s.1).map(|(k, _)| k).collect::<Vec<_>>(),
           "auto_resume": auto_resume})
}

type Done = Box<dyn FnOnce(Value) + Send>;

/// An accounts request, answered on a blocking task of its own (Python answers it on its connection's thread).
pub(crate) fn accounts(host: &Host, server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    let what = msg["what"].as_str().unwrap_or_default().to_owned();
    let tx: Sender = server.connections[&conn].tx.clone();
    match what.as_str() {
        "code" => {
            if let Some(r) = server
                .setup
                .running
                .get(&("accounts", conn))
                .filter(|r| r.live())
                && let (Some(stdin), Some(code)) = (
                    &r.stdin,
                    msg["code"]
                        .as_str()
                        .map(str::trim)
                        .filter(|c| !c.is_empty()),
                )
            {
                let _ = stdin.send(format!("{code}\n"));
            }
            return None;
        }
        "callback" => {
            callback(server, conn, msg, tx);
            return None;
        }
        _ => {}
    }
    let (host, msg) = (host.clone(), msg.clone());
    tokio::task::spawn_blocking(move || {
        let done_host = host.clone();
        let done_msg = msg.clone();
        let done_tx = tx.clone();
        let done: Done = Box::new(move |extra: Value| {
            let mut out = state(&done_host);
            out["what"] = done_msg["what"].clone();
            let mut fields = json!({"what": done_msg["what"]});
            for (k, v) in out.as_object().unwrap() {
                fields[k] = v.clone();
            }
            for (k, v) in extra.as_object().into_iter().flatten() {
                fields[k] = v.clone();
            }
            let _ = done_tx.send(crate::server::reply(&done_msg, "accounts", fields));
        });
        answer(&host, conn, &msg, &tx, done);
    });
    None
}

fn answer(host: &Host, conn: u64, msg: &Value, tx: &Sender, done: Done) {
    let what = msg["what"].as_str().unwrap_or_default();
    let provider = msg["provider"].as_str();
    let profile = msg["id"].as_str().unwrap_or_default().to_owned();
    let dir = host.lock().unwrap().dir.clone();
    let key_of = |profile: &str| {
        let p = store::account(profile)
            .and_then(|a| a["provider"].as_str().map(str::to_owned))
            .unwrap_or_else(|| provider.unwrap_or("claude").to_owned());
        store::usage_key(&p, profile)
    };
    // (Ok(true): answered already, by a task of its own or a sign-in's end)
    let result: Result<bool, StoreError> = (|| {
        match what {
            "list" => {}
            "add" => {
                if provider == Some("claude") && crate::state::truthy(&msg["folder"]) {
                    let folder = signed_in_folder(msg["folder"].as_str().unwrap_or_default())?;
                    store::add(
                        "claude",
                        msg["name"].as_str(),
                        &folder,
                        Some("folder"),
                        None,
                    )?;
                } else if provider == Some("claude") {
                    let token = store::check_token(msg["token"].as_str())?;
                    store::add("claude", msg["name"].as_str(), &token, None, None)?;
                } else if provider == Some("antigravity") && crate::state::truthy(&msg["home"]) {
                    let home =
                        signed_in_antigravity_home(msg["home"].as_str().unwrap_or_default())?;
                    let id = store::add("antigravity", msg["name"].as_str(), &home, None, None)?;
                    crate::providers::antigravity_signed_in(host, &id);
                } else if crate::state::truthy(&msg["home"]) {
                    let home = signed_in_home(msg["home"].as_str().unwrap_or_default())?;
                    store::add("codex", msg["name"].as_str(), &home, None, None)?;
                } else if msg.get("token").is_some() {
                    store::add_codex_key(msg["name"].as_str(), msg["token"].as_str())?;
                } else {
                    return Err(StoreError::Say("subscriptions.not_chatgpt"));
                }
            }
            "rename" => store::rename(&profile, msg["name"].as_str())?,
            "token" => {
                store::replace_token(&profile, msg["token"].as_str())?;
                let mut server = host.lock().unwrap();
                let sid = chat_of(&server, conn, msg);
                ended(
                    &mut server,
                    sid.as_deref(),
                    ("token", conn),
                    Value::Null,
                    None,
                    true,
                );
            }
            "remove" => {
                let removed = store::account(&profile);
                let (provider, folder, kind) = store::remove(&profile)?;
                forget_usage(&profile);
                if store::made_here(&kind, &folder) {
                    if provider == "claude" {
                        sign_out(&folder);
                    }
                    let _ = fs::remove_dir_all(&folder);
                }
                forget_seen_limits(&dir, &profile);
                if removed.is_some_and(|r| r["provider"] == "antigravity")
                    && store::selected("antigravity").is_empty()
                    && !crate::providers::antigravity_cli_signed_in(host)
                    && let Some(first) = store::listing()
                        .into_iter()
                        .find(|a| a["provider"] == "antigravity")
                {
                    account_kept(
                        &mut host.lock().unwrap(),
                        "antigravity",
                        first["id"].as_str().unwrap_or_default(),
                    );
                }
            }
            "disable" | "auto_disable" => {
                let key = key_of(&profile);
                let on = crate::state::truthy(&msg["on"]);
                if what == "disable" {
                    store::set_switch(&key, Some(on), None)?;
                } else {
                    store::set_switch(&key, None, Some(on))?;
                }
                let off = what == "disable" && on;
                let mut server = host.lock().unwrap();
                if off {
                    subscription_disabled(&mut server, &key);
                } else {
                    crate::hostresume::switched(&mut server);
                }
            }
            "auto_resume" => {
                store::set_auto_resume(&key_of(&profile), crate::state::truthy(&msg["on"]))?;
                crate::hostresume::switched(&mut host.lock().unwrap());
            }
            "use" => use_account(host, &msg["session"], &profile)?,
            "usage" => {
                usage_answer(host, msg, tx);
                return Ok(true);
            }
            "sign_in" => {
                let of = store::account(&profile)
                    .and_then(|a| a["provider"].as_str().map(str::to_owned));
                if provider == Some("claude") || of.as_deref() == Some("claude") {
                    return claude_sign_in(host, conn, msg, tx).map(|_| true);
                }
                if provider == Some("antigravity") || of.as_deref() == Some("antigravity") {
                    crate::deps::missing("antigravity")
                        .map(|dep| {
                            Err(StoreError::Os(std::io::Error::other(crate::deps::say(
                                &dep,
                                "programs.antigravity",
                            ))))
                        })
                        .unwrap_or(Ok(()))?;
                    return crate::providers::antigravity_sign_in(host, conn, msg, tx)
                        .map(|_| true);
                }
                return codex_sign_in(host, conn, msg, tx).map(|_| true);
            }
            _ => {
                return Err(StoreError::Os(std::io::Error::other(
                    "accounts takes list, add, rename, token, remove, disable, auto_disable, auto_resume, use, usage, sign_in, code or callback",
                )));
            }
        }
        Ok(false)
    })();
    match result {
        Ok(true) => {}
        Ok(false) => done(json!({})),
        Err(e) => done(json!({"error": said(&e)})),
    }
}

/// The accounts reply with the state, for a request answered later (usage, a sign-in's end).
fn finish(host: &Host, tx: &Sender, msg: &Value, extra: Value) {
    let mut fields = json!({"what": msg["what"]});
    for (k, v) in state(host).as_object().unwrap() {
        fields[k] = v.clone();
    }
    for (k, v) in extra.as_object().into_iter().flatten() {
        fields[k] = v.clone();
    }
    let _ = tx.send(crate::server::reply(msg, "accounts", fields));
}

fn exhausted_now(host: &Host, key: &str, limits: &[Limit], provider: &str) {
    let reset = store::limits_reset(limits, provider, None);
    if store::limits_exhausted(limits, provider, None)
        && store::exhausted(key, reset.map(crate::hostresume::after))
    {
        subscription_disabled(&mut host.lock().unwrap(), key);
    }
}

/// A subscription's usage (profile; "": the CLI's own sign-in of provider).
pub(crate) fn usage_answer(host: &Host, msg: &Value, tx: &Sender) {
    let dir = host.lock().unwrap().dir.clone();
    let profile = msg["id"].as_str().unwrap_or_default();
    let mut provider = msg["provider"].as_str().unwrap_or("claude").to_owned();
    if !profile.is_empty()
        && let Some(p) =
            store::account(profile).and_then(|a| a["provider"].as_str().map(str::to_owned))
    {
        provider = p;
    }
    let done = |extra: Value| finish(host, tx, msg, extra);
    if provider == "antigravity" {
        let key = store::usage_key("antigravity", profile);
        let limits = plan_usage(profile, &provider).ok().flatten();
        let tracked = store::antigravity_usage(profile).unwrap_or(Value::Null);
        if let Some(limits) = limits {
            note_quota(&dir, &key, &limits);
            exhausted_now(host, &key, &limits, "antigravity");
            return done(json!({"usage": limits_json(&limits), "tracked": tracked}));
        }
        if let Some((limits, at)) = seen_limits(&dir, &key) {
            return done(
                json!({"usage": limits_json(&limits), "as_of": at.round_ties_even() as i64, "tracked": tracked}),
            );
        }
        return done(json!({"usage": null, "tracked": tracked}));
    }
    if !profile.is_empty() && store::api_key(profile) {
        return done(json!({"usage": null, "api_key": true}));
    }
    let limits = match plan_usage(profile, &provider) {
        Ok(l) => l,
        Err(StoreError::Say(key)) if key == "subscriptions.codex_signed_out" => {
            return done(json!({"error": wording::say(key, &[])}));
        }
        Err(_) => {
            let key = if provider == "codex" {
                "subscriptions.codex_usage_failed"
            } else {
                "subscriptions.usage_failed"
            };
            return done(json!({"error": wording::say(key, &[])}));
        }
    };
    let key = store::usage_key(&provider, profile);
    match limits {
        None if provider == "claude"
            && store::account(profile).is_some_and(|a| a["kind"] == "token") =>
        {
            match seen_limits(&dir, &key) {
                None => done(json!({"usage": null, "after_turn": true})),
                Some((limits, at)) => done(
                    json!({"usage": limits_json(&limits), "as_of": at.round_ties_even() as i64}),
                ),
            }
        }
        None => done(json!({"usage": null})),
        Some(limits) => {
            exhausted_now(host, &key, &limits, &provider);
            done(json!({"usage": limits_json(&limits)}))
        }
    }
}

fn signed_in_home(location: &str) -> Result<String, StoreError> {
    let dir = crate::state::real(&store::expand(location.trim()));
    let auth = read_json(&dir.join("auth.json")).unwrap_or(Value::Null);
    let mode_ok = auth["auth_mode"].is_null() || auth["auth_mode"] == "chatgpt";
    if !auth.is_object()
        || !mode_ok
        || !auth["tokens"].is_object()
        || !crate::state::truthy(&auth["tokens"]["access_token"])
    {
        return Err(StoreError::Say("subscriptions.not_chatgpt"));
    }
    Ok(dir.to_string_lossy().into_owned())
}

fn signed_in_folder(location: &str) -> Result<String, StoreError> {
    let folder = crate::state::real(&store::expand(location.trim()));
    let exe = claude_cli().ok_or(StoreError::Say("subscriptions.no_claude"))?;
    let env = store::folder_env(&claude_env(), &folder.to_string_lossy());
    if !folder.is_dir() || !crate::state::truthy(&auth_status(&exe, &env)["loggedIn"]) {
        return Err(StoreError::Say("subscriptions.not_signed_in_folder"));
    }
    store::share(&folder);
    Ok(folder.to_string_lossy().into_owned())
}

fn signed_in_antigravity_home(location: &str) -> Result<String, StoreError> {
    let home = crate::state::real(&store::expand(location.trim()));
    let default_home = crate::state::real(&store::expand("~/.gemini"));
    if !home.is_dir() || home == default_home {
        return Err(StoreError::Say("subscriptions.not_antigravity_home"));
    }
    if let Some(dep) = crate::deps::missing("antigravity") {
        return Err(StoreError::Os(std::io::Error::other(crate::deps::say(
            &dep,
            "programs.antigravity",
        ))));
    }
    if !crate::providers::antigravity_probe_home(&home) {
        return Err(StoreError::Say("subscriptions.antigravity_failed"));
    }
    Ok(home.to_string_lossy().into_owned())
}

/// claude auth logout run with a Claude folder, so its Keychain item goes too.
fn sign_out(folder: &str) {
    let Some(exe) = claude_cli() else { return };
    if let Ok(child) = Command::new(exe)
        .args(["auth", "logout"])
        .env_clear()
        .envs(store::folder_env(&claude_env(), folder))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        let _ = wait_output(child, Duration::from_secs(30));
    }
}

/// claude auth login run here with a Claude account's own folder (a new one's, or an account's to sign in again).
fn claude_sign_in(host: &Host, conn: u64, msg: &Value, tx: &Sender) -> Result<(), StoreError> {
    let key = ("accounts", conn);
    if host
        .lock()
        .unwrap()
        .setup
        .running
        .get(&key)
        .is_some_and(Running::live)
    {
        finish(
            host,
            tx,
            msg,
            json!({"error": "this connection runs a sign-in already"}),
        );
        return Ok(());
    }
    let exe = claude_cli().ok_or(StoreError::Say("subscriptions.no_claude"))?;
    let given = msg["id"].as_str().unwrap_or_default();
    let fresh = given.is_empty();
    let name = if fresh {
        store::check_name("claude", msg["name"].as_str())?
    } else {
        String::new()
    };
    let profile = if fresh { uuid_hex() } else { given.to_owned() };
    let folder = if fresh {
        store::new_claude_folder(&profile)?
            .to_string_lossy()
            .into_owned()
    } else {
        let f = store::claude_folder(&profile)?;
        store::share(Path::new(&f));
        f
    };
    let mut env = store::folder_env(&claude_env(), &folder);
    no_browser(&mut env);
    let mut cmd = Command::new(&exe);
    cmd.args(["auth", "login"]).env_clear().envs(&env);
    let (mut child, out) = match spawn_merged(&mut cmd, true) {
        Ok(x) => x,
        Err(e) => {
            if fresh {
                let _ = fs::remove_dir_all(&folder);
            }
            return Err(StoreError::Os(e));
        }
    };
    let done_flag = Arc::new(AtomicBool::new(false));
    let sid = {
        let mut server = host.lock().unwrap();
        server
            .setup
            .running
            .insert(key, running(&mut child, &done_flag));
        let sid = chat_of(&server, conn, msg);
        began(&mut server, sid.as_deref(), key);
        sid
    };
    let (host, msg, tx) = (host.clone(), msg.clone(), tx.clone());
    std::thread::spawn(move || {
        let mut got: Vec<String> = vec![];
        lines(out, |line| {
            let line = ESCAPES
                .replace_all(&line, "")
                .replace(PROMPT, "")
                .trim()
                .to_owned();
            if !line.is_empty() {
                got.push(line.clone());
                let _ = tx.send(crate::server::reply(
                    &msg,
                    "accounts",
                    json!({"what": "sign_in", "line": line}),
                ));
            }
        });
        let code = child.wait().map(returncode).unwrap_or(-1);
        done_flag.store(true, Ordering::SeqCst);
        let who = if code == 0 {
            signed_in_as(&auth_status(&exe, &env))
        } else {
            Value::Null
        };
        let discard = || {
            if code == 0 {
                sign_out(&folder);
            }
            let _ = fs::remove_dir_all(&folder);
        };
        let extra = if who.is_null() {
            if fresh {
                discard();
            }
            let failed = got.iter().rev().find(|x| {
                let l = x.to_lowercase();
                l.starts_with("login failed") || l.starts_with("error")
            });
            let why = failed.cloned().unwrap_or_else(|| match got.last() {
                Some(last) if code != -15 && code != 130 => last.clone(),
                _ => wording::say("subscriptions.claude_failed", &[]),
            });
            json!({"error": why})
        } else if fresh {
            match store::add(
                "claude",
                Some(&name),
                &folder,
                Some("folder"),
                Some(&profile),
            ) {
                Ok(_) => json!({"signed_in": true, "who": who}),
                Err(e) => {
                    discard();
                    json!({"error": said(&e)})
                }
            }
        } else {
            forget_usage(&profile);
            json!({"signed_in": true, "who": who})
        };
        if let Some(sid) = sid.as_deref() {
            let mut server = host.lock().unwrap();
            let cancelled = !server.connections.contains_key(&conn) || code == -15 || code == 130;
            let why = (!cancelled && extra.get("signed_in").is_none()).then(|| {
                extra["error"].as_str().map_or_else(
                    || wording::say("subscriptions.claude_failed", &[]),
                    str::to_owned,
                )
            });
            ended(
                &mut server,
                Some(sid),
                key,
                extra["who"].clone(),
                why,
                extra.get("signed_in").is_some(),
            );
        }
        finish(&host, &tx, &msg, extra);
    });
    Ok(())
}

fn uuid_hex() -> String {
    crate::state::new_id().replace('-', "")
}

/// codex login into a new profile folder or an account's own: the browser's way, or the device code's.
fn codex_sign_in(host: &Host, conn: u64, msg: &Value, tx: &Sender) -> Result<(), StoreError> {
    let key = ("accounts", conn);
    if host
        .lock()
        .unwrap()
        .setup
        .running
        .get(&key)
        .is_some_and(Running::live)
    {
        finish(
            host,
            tx,
            msg,
            json!({"error": "this connection runs a sign-in already"}),
        );
        return Ok(());
    }
    let given = msg["id"].as_str().unwrap_or_default().to_owned();
    let fresh = given.is_empty();
    if fresh && msg["name"].as_str().unwrap_or_default().trim().is_empty() {
        return Err(StoreError::Say("subscriptions.enter_name"));
    }
    if let Some(dep) = crate::deps::missing("codex") {
        return Err(StoreError::Os(std::io::Error::other(crate::deps::say(
            &dep,
            "programs.codex",
        ))));
    }
    let directory = if fresh {
        let d = store::make_folder("codex-")?;
        if let Err(e) = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(d.join("config.toml"))
            .and_then(|mut f| f.write_all(b"cli_auth_credentials_store = \"file\"\n"))
        {
            let _ = fs::remove_dir_all(&d);
            return Err(StoreError::Os(e));
        }
        d.to_string_lossy().into_owned()
    } else {
        store::codex_home(&given)?
    };
    let method = if msg["method"] == "device" {
        "device"
    } else {
        "browser"
    };
    let started = run_codex_login(
        host.clone(),
        conn,
        msg.clone(),
        tx.clone(),
        directory.clone(),
        fresh,
        method,
    );
    if let Err(e) = started {
        if fresh {
            let _ = fs::remove_dir_all(&directory);
        }
        return Err(StoreError::Os(e));
    }
    Ok(())
}

fn run_codex_login(
    host: Host,
    conn: u64,
    msg: Value,
    tx: Sender,
    directory: String,
    fresh: bool,
    method: &'static str,
) -> std::io::Result<()> {
    let exe = crate::codex::exe().unwrap_or_else(|| PathBuf::from("codex"));
    let mut cmd = Command::new(&exe);
    cmd.args(["-c", "cli_auth_credentials_store=\"file\"", "login"]);
    if method == "device" {
        cmd.arg("--device-auth");
    }
    cmd.env("BROWSER", "true").env("CODEX_HOME", &directory);
    let (mut child, out) = spawn_merged(&mut cmd, false)?;
    let done_flag = Arc::new(AtomicBool::new(false));
    let key = ("accounts", conn);
    {
        let mut server = host.lock().unwrap();
        server
            .setup
            .running
            .insert(key, running(&mut child, &done_flag));
    }
    let _ = tx.send(crate::server::reply(
        &msg,
        "accounts",
        json!({"what": "sign_in", "login": {"state": "signing_in", "method": method}}),
    ));
    std::thread::spawn(move || {
        let (mut got, mut page, mut code, mut port): (
            Vec<String>,
            Option<String>,
            Option<String>,
            Option<u16>,
        ) = (vec![], None, None, None);
        let mut after_code = false;
        let mut told: Option<(String, Option<String>)> = None;
        lines(out, |line| {
            let line = ESCAPES.replace_all(&line, "").trim().to_owned();
            if line.is_empty() {
                return;
            }
            got.push(line.clone());
            if page.is_none()
                && let Some(m) = URL.find(&line)
            {
                let p = m.as_str().trim_end_matches(['.', ',', ')']).to_owned();
                port = if method == "browser" {
                    callback_port(&p)
                } else {
                    None
                };
                page = Some(p);
            } else if method == "device"
                && code.is_none()
                && (DEVICE_CODE.is_match(&line) || after_code && !line.contains(' '))
            {
                code = Some(line.clone());
            }
            after_code = code.is_none() && line.to_lowercase().contains("code");
            if let Some(p) = &page
                && told.as_ref() != Some(&(p.clone(), code.clone()))
            {
                told = Some((p.clone(), code.clone()));
                if let Some(r) = host.lock().unwrap().setup.running.get_mut(&key) {
                    r.port = port;
                }
                let mut login = json!({"state": "signing_in", "method": method, "url": p});
                if let Some(c) = &code {
                    login["code"] = json!(c);
                }
                if let Some(port) = port {
                    login["port"] = json!(port);
                    login["opened"] = json!(cfg!(target_os = "macos"));
                }
                let _ = tx.send(crate::server::reply(
                    &msg,
                    "accounts",
                    json!({"what": "sign_in", "login": login}),
                ));
            }
        });
        let rc = child.wait().map(returncode).unwrap_or(-1);
        done_flag.store(true, Ordering::SeqCst);
        let ok = rc == 0 && Path::new(&directory).join("auth.json").is_file();
        let gone = {
            let mut server = host.lock().unwrap();
            if let Some(r) = server.setup.running.get_mut(&key) {
                r.port = None;
            }
            !server.connections.contains_key(&conn)
        };
        if !ok
            && method == "browser"
            && got.iter().any(|x| x.contains("already in use"))
            && !gone
            && rc != -15
            && rc != 130
        {
            match run_codex_login(
                host.clone(),
                conn,
                msg.clone(),
                tx.clone(),
                directory.clone(),
                fresh,
                "device",
            ) {
                Ok(()) => return,
                Err(e) => got.push(os_text(&e, None)),
            }
        }
        let profile = msg["id"].as_str().unwrap_or_default();
        if ok && fresh {
            if let Err(e) = store::add("codex", msg["name"].as_str(), &directory, None, None) {
                let _ = fs::remove_dir_all(&directory);
                let why = said(&e);
                return finish(
                    &host,
                    &tx,
                    &msg,
                    json!({"error": why, "login": {"state": "failed", "method": method, "reason": why}}),
                );
            }
        } else if !ok && fresh {
            let _ = fs::remove_dir_all(&directory);
        } else if ok {
            forget_usage(profile);
        }
        if !ok {
            let why = got
                .iter()
                .rev()
                .find(|x| x.to_lowercase().starts_with("error"))
                .cloned()
                .or_else(|| {
                    got.last()
                        .filter(|l| Some(*l) != page.as_ref() && Some(*l) != code.as_ref())
                        .cloned()
                })
                .unwrap_or_else(|| wording::say("subscriptions.codex_failed", &[]));
            return finish(
                &host,
                &tx,
                &msg,
                json!({"error": why, "login": {"state": "failed", "method": method, "reason": why}}),
            );
        }
        let who = codex_who(Path::new(&directory));
        finish(
            &host,
            &tx,
            &msg,
            json!({"signed_in": true, "who": who, "login": {"state": "signed_in", "method": method, "who": who}}),
        );
    });
    Ok(())
}

/// The port of the 127.0.0.1 address a browser sign-in's page sends the browser back to, or None.
fn callback_port(page: &str) -> Option<u16> {
    let url = url::Url::parse(page).ok()?;
    let back = url
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")?
        .1
        .into_owned();
    let back = url::Url::parse(&back).ok()?;
    matches!(back.host_str(), Some("127.0.0.1" | "localhost"))
        .then(|| back.port())
        .flatten()
}

/// Whose a CODEX_HOME's ChatGPT sign-in is: the email its id token names.
fn codex_who(directory: &Path) -> Value {
    use base64::Engine as _;
    let email = (|| {
        let auth = read_json(&directory.join("auth.json"))?;
        let token = auth["tokens"]["id_token"].as_str()?;
        let body = token.split('.').nth(1)?;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(body.trim_end_matches('='))
            .ok()?;
        let claims: Value = serde_json::from_slice(&bytes).ok()?;
        claims["email"]
            .as_str()
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
    })();
    email.map_or(Value::Null, |e| json!(e))
}

/// The address a browser ended on, sent on to the browser sign-in this connection runs (codex's own server here).
fn callback(server: &Server, conn: u64, msg: &Value, tx: Sender) {
    let mut tag = json!({"what": "callback"});
    if !msg["cb"].is_null() {
        tag["cb"] = msg["cb"].clone();
    }
    let say = |extra: Value| {
        let mut out = tag.clone();
        for (k, v) in extra.as_object().unwrap() {
            out[k] = v.clone();
        }
        crate::server::reply(msg, "accounts", out)
    };
    let running = server
        .setup
        .running
        .get(&("accounts", conn))
        .filter(|r| r.live());
    let port = running.and_then(|r| r.port);
    let Some(port) = port else {
        let _ = tx.send(say(
            json!({"error": wording::say("subscriptions.no_sign_in", &[])}),
        ));
        return;
    };
    let sent = url::Url::parse(msg["url"].as_str().unwrap_or_default().trim()).ok();
    let Some(query) = sent
        .filter(|s| s.path().ends_with("/auth/callback"))
        .and_then(|s| s.query().filter(|q| !q.is_empty()).map(str::to_owned))
    else {
        let _ = tx.send(say(
            json!({"error": wording::say("subscriptions.not_callback", &[])}),
        ));
        return;
    };
    let msg = msg.clone();
    std::thread::spawn(move || {
        let say = |extra: Value| {
            let mut out = tag.clone();
            for (k, v) in extra.as_object().unwrap() {
                out[k] = v.clone();
            }
            crate::server::reply(&msg, "accounts", out)
        };
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .new_agent();
        let mut path = format!("/auth/callback?{query}");
        for _ in 0..3 {
            let got = agent.get(format!("http://127.0.0.1:{port}{path}")).call();
            let mut r = match got {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(say(json!({"error": e.to_string()})));
                    return;
                }
            };
            let status = r.status().as_u16();
            let kind = r
                .headers()
                .get("Content-Type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let location = r
                .headers()
                .get("Location")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let body = r
                .body_mut()
                .with_config()
                .limit(1 << 20)
                .read_to_vec()
                .unwrap_or_default();
            if [301, 302, 303, 307].contains(&status)
                && let Some(loc) = &location
            {
                let back = url::Url::parse(loc).or_else(|_| {
                    url::Url::parse(&format!("http://127.0.0.1:{port}")).and_then(|b| b.join(loc))
                });
                if let Ok(back) = back {
                    let own = !loc.contains("://")
                        || matches!(back.host_str(), Some("127.0.0.1" | "localhost"))
                            && back.port() == Some(port);
                    if own {
                        path = back.path().to_owned()
                            + &back.query().map(|q| format!("?{q}")).unwrap_or_default();
                        continue;
                    }
                }
            }
            let mut page =
                json!({"status": status, "type": kind, "body": String::from_utf8_lossy(&body)});
            if let Some(loc) = location {
                page["location"] = json!(loc);
            }
            let _ = tx.send(say(json!({"page": page})));
            return;
        }
        let _ = tx.send(say(
            json!({"error": wording::say("host_status.no_answer", &[])}),
        ));
    });
}

// ---- a chat on a subscription

/// The account a chat on program's models goes on under, picked for it while it waits for its turn's end.
static ACCOUNT_TO: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// The id of the account a chat's agent runs under ("": the CLI's own sign-in, or a model on no subscription).
pub(crate) fn profile(meta: &Value) -> String {
    let program = crate::sessions::program(&meta["model"]);
    if !store::PROVIDERS.contains(&program) {
        return String::new();
    }
    if let Some(to) = meta["id"]
        .as_str()
        .and_then(|id| ACCOUNT_TO.lock().unwrap().get(id).cloned())
    {
        return to;
    }
    meta["profiles"][program]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A chat's subscription's usage key, or None for a model on none.
pub(crate) fn subscription(meta: &Value) -> Option<String> {
    let program = crate::sessions::program(&meta["model"]);
    store::PROVIDERS
        .contains(&program)
        .then(|| store::usage_key(program, &profile(meta)))
}

/// What a session's listing says of its account: (account, account_gone, account_disabled).
pub(crate) fn listed(meta: &Value) -> (Value, bool, bool) {
    let profile = profile(meta);
    let account = store::account(&profile).unwrap_or(Value::Null);
    let child_draft = meta["draft"] == true && crate::state::truthy(&meta["spawned_by"]);
    let disabled = !child_draft && subscription(meta).is_some_and(|k| store::disabled(&k));
    (
        account.clone(),
        !profile.is_empty() && account.is_null(),
        disabled,
    )
}

/// A provider's account a new chat takes, picked: kept, and the new chats not written in yet take it.
pub(crate) fn account_kept(server: &mut Server, program: &str, profile: &str) {
    if store::select(program, profile).is_err() {
        return;
    }
    let dir = server.dir.clone();
    for s in server.sessions.values_mut() {
        if s.meta["draft"] == true
            && s.process.is_none()
            && !crate::state::truthy(&s.meta["fork_from"])
            && !crate::state::truthy(&s.meta["spawned_by"])
            && !crate::state::truthy(&s.meta["account_picked"])
        {
            if !s.meta["profiles"].is_object() {
                s.meta["profiles"] = json!({});
            }
            s.meta["profiles"][program] = json!(profile);
            let _ = s.save(&dir);
        }
    }
    server.dirty = true;
}

/// A subscription disabled: every chat on it stopped, and listed so.
pub(crate) fn subscription_disabled(server: &mut Server, key: &str) {
    crate::hostresume::forget();
    let dir = server.dir.clone();
    for s in server.sessions.values_mut() {
        if subscription(&s.meta).as_deref() != Some(key) {
            continue;
        }
        // (not resumed onto it: disabled by hand)
        if !crate::hostresume::wanted(&s.meta)
            && s.meta
                .as_object_mut()
                .and_then(|m| m.shift_remove("resume_at"))
                .is_some()
        {
            let _ = s.save(&dir);
        }
        if let Some(proc) = s.process.as_mut().filter(|p| !p.stopping) {
            proc.stop(false, false);
            eprintln!(
                "baude-server: {}: its subscription's disabled: its agent stopped",
                s.session_id()
            );
        }
    }
    server.dirty = true;
}

/// A chat moved onto another of its host's accounts for its model's provider (serversessions.use_account).
fn use_account(host: &Host, sid: &Value, profile: &str) -> Result<(), StoreError> {
    let (program, was, transcript, thread) = {
        let mut server = host.lock().unwrap();
        let dir = server.dir.clone();
        let s = sid.as_str().and_then(|sid| server.sessions.get(sid));
        let program = s.map(|s| crate::sessions::program(&s.meta["model"]));
        let Some(program) = program.filter(|p| store::PROVIDERS.contains(p)) else {
            return Err(StoreError::Say("subscriptions.no_account_here"));
        };
        let s = s.unwrap();
        if !profile.is_empty() && store::account(profile).is_none_or(|a| a["provider"] != program) {
            return Err(StoreError::Say("subscriptions.gone"));
        }
        let sid = s.session_id().to_owned();
        let was = s.meta["profiles"][program]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if profile == was {
            ACCOUNT_TO.lock().unwrap().remove(&sid);
            account_kept(&mut server, program, profile);
            return Ok(());
        }
        if program == "antigravity" && s.meta["draft"] != true {
            return Err(StoreError::Say("subscriptions.antigravity_switch_existing"));
        }
        if s.busy {
            // (mid-turn: moved once it's over)
            ACCOUNT_TO.lock().unwrap().insert(sid, profile.to_owned());
            server.dirty = true;
            return Ok(());
        }
        let transcript = if program == "claude" && !s.keeps_transcript() {
            s.transcript(&dir)
        } else {
            None
        };
        (
            program,
            was,
            transcript,
            s.meta["cli_id"].as_str().map(str::to_owned),
        )
    };
    let sid = sid.as_str().unwrap_or_default().to_owned();
    let path = carry_chat(
        program,
        thread.as_deref(),
        transcript.as_deref(),
        &was,
        profile,
    )
    .map_err(|e| {
        eprintln!("baude-server: {sid}: not moved to another account: {e}");
        StoreError::Os(std::io::Error::other(e))
    })?;
    let mut server = host.lock().unwrap();
    let dir = server.dir.clone();
    let Some(s) = server.sessions.get_mut(&sid) else {
        return Ok(());
    };
    if !s.meta["profiles"].is_object() {
        s.meta["profiles"] = json!({});
    }
    s.meta["profiles"][program] = json!(profile);
    if program == "antigravity" {
        s.meta.as_object_mut().unwrap().shift_remove("cli_id");
    }
    s.meta["account_picked"] = json!(true);
    ACCOUNT_TO.lock().unwrap().remove(&sid);
    if program == "claude" {
        let _ = store::use_claude_session(&sid, profile);
        if let Some(path) = path {
            s.meta["path"] = json!(path);
        }
    }
    if let Some(proc) = s.process.as_mut().filter(|p| !p.stopping) {
        proc.stop(false, false);
    }
    let _ = s.save(&dir);
    account_kept(&mut server, program, profile);
    Ok(())
}

/// A chat's own record carried from the account it ran under to the one it goes on under (accounts.carry_chat):
/// Codex's rollouts from one CODEX_HOME to the other; claude's transcript into the account's projects folder.
fn carry_chat(
    program: &str,
    thread: Option<&str>,
    transcript: Option<&Path>,
    was: &str,
    now: &str,
) -> Result<Option<String>, String> {
    let carry = |source: &Path, to: &Path| -> Result<(), String> {
        if crate::state::real(source) == crate::state::real(to) {
            return Ok(());
        }
        let newer = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
        if to.exists() && newer(to) >= newer(source) {
            return Ok(());
        }
        let parent = to.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(|e| os_text(&e, Some(parent)))?;
        let temp = parent.join(format!(
            ".{}.{}.tmp",
            to.file_name().unwrap_or_default().to_string_lossy(),
            uuid_hex()
        ));
        let result = fs::copy(source, &temp)
            .and_then(|_| {
                if let Some(t) = newer(source) {
                    let _ = fs::File::options()
                        .write(true)
                        .open(&temp)
                        .and_then(|f| f.set_modified(t));
                }
                fs::rename(&temp, to)
            })
            .map_err(|e| os_text(&e, Some(source)));
        let _ = fs::remove_file(&temp);
        result
    };
    if program == "codex" {
        let home = |p: &str| -> Option<PathBuf> {
            if p.is_empty() {
                Some(
                    env::var_os("CODEX_HOME")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| store::expand("~/.codex")),
                )
            } else {
                store::codex_home(p).ok().map(PathBuf::from)
            }
        };
        let (Some(thread), Some(source), Some(target)) = (thread, home(was), home(now)) else {
            return Ok(None);
        };
        if was == now {
            return Ok(None);
        }
        let mut found = vec![];
        walk(&source.join("sessions"), &mut |p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy();
            if n.starts_with("rollout-") && n.ends_with(&format!("{thread}.jsonl")) {
                found.push(p.to_owned());
            }
        });
        for p in found {
            let rel = p.strip_prefix(&source).unwrap_or(&p);
            carry(&p, &target.join(rel))?;
        }
        return Ok(None);
    }
    let Some(transcript) = transcript.filter(|t| t.exists()) else {
        return Ok(None);
    };
    let project = transcript
        .parent()
        .and_then(|p| p.file_name())
        .unwrap_or_default();
    let projects = if !now.is_empty() && store::account(now).is_some_and(|a| a["kind"] == "folder")
    {
        let mine = store::credential("claude", now).map_err(|e| said(&e))?;
        let mine = Path::new(&mine).join("projects");
        if fs::symlink_metadata(&mine).is_ok() {
            crate::state::real(&mine)
        } else {
            crate::state::real(&store::claude_home().join("projects"))
        }
    } else {
        crate::state::real(&store::claude_home().join("projects"))
    };
    let to = projects
        .join(project)
        .join(transcript.file_name().unwrap_or_default());
    carry(transcript, &to)?;
    Ok(Some(to.to_string_lossy().into_owned()))
}

fn walk(dir: &Path, each: &mut dyn FnMut(&Path)) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk(&p, each);
        } else {
            each(&p);
        }
    }
}

/// What a chat's claude said, as its account hears it (claude.py's reader): the session it's in remembered on its
/// account, a usage limit that refused its turn kept (till when), its rate_limit_events kept as its subscription's
/// usage (usage_seen.json) and the subscription auto-disabled where that says it's exhausted; and its sign-in
/// moved (heard).
/// What a chat's agent said that's the host's own: its account's limits and sign-in (claude's), and an adapter's
/// notes for the host (Codex's: its thread's id, when a limit resets, its subscription used up). Whether it's
/// taken here (true: not a head's).
pub(crate) fn claude_message(
    server: &mut Server,
    session: &mut crate::state::Session,
    msg: &Value,
) -> bool {
    let sid = session.session_id().to_owned();
    crate::hostkept::heard(server, session, msg);
    match (msg["type"].as_str(), msg["subtype"].as_str()) {
        (Some("_stopping"), _) => {
            // (an adapter's agent that can't go on, stopping itself: as one the host stopped)
            if let Some(proc) = session.process.as_mut() {
                proc.stopping = true;
            }
            return true;
        }
        (Some("_limit_reset"), _) => {
            if let Some(reset) = msg["reset"].as_f64() {
                server.setup.limit_resets.insert(sid, reset);
            }
            return true;
        }
        (Some("_codex_exhausted"), _) => {
            let key = store::usage_key("codex", msg["profile"].as_str().unwrap_or_default());
            let reset = msg["reset"].as_f64();
            if store::exhausted(&key, reset.map(crate::hostresume::after)) {
                limit_reached(server, session, &key, reset);
            }
            return true;
        }
        (Some("_agy_models"), _) => {
            // (a chat's agy said its account's models: antigravity.rs's catalog)
            let choices = msg["choices"].as_array().cloned().unwrap_or_default();
            if crate::antigravity::model_update(
                choices,
                msg["profile"].as_str().unwrap_or_default(),
            ) {
                server.info_dirty = true;
            }
            return true;
        }
        (Some("_agy_exhausted"), _) => {
            // (agy said its quota's used up: the subscription disabled only where its limits say every other model
            // family's used up too, so chats on another family go on)
            let profile = msg["profile"].as_str().unwrap_or_default();
            let key = store::usage_key("antigravity", profile);
            let reset = msg["reset"].as_f64();
            let read = last_usage().remove(&key).map(|r| r.1);
            if all_families_exhausted(read.as_deref(), msg["model"].as_str())
                && store::exhausted(&key, reset.map(crate::hostresume::after))
            {
                limit_reached(server, session, &key, reset);
            }
            return true;
        }
        (Some("system"), Some("codex_discard_empty_thread")) => {
            session.meta.as_object_mut().unwrap().shift_remove("cli_id");
            let _ = session.save(&server.dir);
            return true;
        }
        (Some("system"), Some("codex_turn_started")) => {
            if session.meta["ephemeral"] != true && session.meta["cli_id"] != msg["session_id"] {
                session.meta["cli_id"] = msg["session_id"].clone();
                session.meta["codex_started"] = json!(true);
                let _ = session.save(&server.dir);
            }
            return false;
        }
        (Some("system"), Some("codex_context")) => {
            crate::sessions::keep_context(server, session, &msg["usage"]);
            return false;
        }
        _ => {}
    }
    if crate::sessions::program(&session.meta["model"]) != "claude" {
        return false;
    }
    let profile = profile(&session.meta);
    if msg["type"] == "system"
        && msg["subtype"] == "init"
        && let Some(cli) = msg["session_id"].as_str().filter(|c| !c.is_empty())
        && !profile.is_empty()
        && server.setup.remembered.insert(sid.clone())
    {
        let _ = store::remember_claude_session(cli, &profile);
    }
    if let Some(reset) = claude_limit(msg) {
        server.setup.limit_resets.insert(sid.clone(), reset);
    }
    if msg["type"] == "rate_limit_event" {
        let key = store::usage_key("claude", &profile);
        let reset = server.setup.limit_resets.get(&sid).copied();
        let until = reset.map(crate::hostresume::after);
        if note_limits(&server.dir, &key, &msg["rate_limit_info"]) && store::exhausted(&key, until)
        {
            limit_reached(server, session, &key, reset);
        }
    }
    heard(server, &sid, msg);
    false
}

/// Whether an Antigravity subscription's limits say every quota family's used up, spent_model's counted as used up.
fn all_families_exhausted(limits: Option<&[Limit]>, spent_model: Option<&str>) -> bool {
    let Some(limits) = limits.filter(|l| !l.is_empty()) else {
        return false;
    };
    let rows: Vec<&Limit> = limits.iter().filter(|l| !l.0.contains("overage")).collect();
    let spent = store::model_family("antigravity", spent_model);
    ["gemini", "claude_gpt"]
        .iter()
        .filter(|f| Some(**f) != spent)
        .all(|fam| {
            let of: Vec<&&Limit> = rows
                .iter()
                .filter(|r| r.0.starts_with(&format!("{fam}_")))
                .collect();
            !of.is_empty() && of.iter().any(|r| r.1 >= 100.0)
        })
}

/// A chat's subscription (key) disabled as its agent said it's used up (reset: when the limit resets): its agent
/// stopped, every chat on it turned off (subscription_disabled), and its resume kept for when the limit resets.
fn limit_reached(
    server: &mut Server,
    session: &mut crate::state::Session,
    key: &str,
    reset: Option<f64>,
) {
    let sid = session.session_id().to_owned();
    if subscription(&session.meta).as_deref() == Some(key)
        && let Some(proc) = session.process.as_mut().filter(|p| !p.stopping)
    {
        proc.stop(false, false);
        eprintln!("baude-server: {sid}: its subscription's disabled: its agent stopped");
    }
    subscription_disabled(server, key);
    // (this chat's resume kept for when the limit resets, as it's what the limit stopped)
    if subscription(&session.meta).as_deref() == Some(key)
        && crate::hostresume::keep(server, session, reset).is_none()
        && !crate::hostresume::wanted(&session.meta)
    {
        crate::hostresume::drop_resume(server, session);
    }
}

/// hostresume.claude_limit: when the limit a Claude Code message says refused its request resets, or None.
fn claude_limit(msg: &Value) -> Option<f64> {
    let info = if msg["type"] == "rate_limit_event" {
        &msg["rate_limit_info"]
    } else if msg["type"] == "assistant" && msg["error"] == "rate_limit" {
        let p = &msg["apiErrorParams"]["rate_limit_info"];
        if crate::state::truthy(p) {
            p
        } else {
            &msg["rate_limit_info"]
        }
    } else {
        return None;
    };
    if !info.is_object() || info["status"] != "rejected" {
        return None;
    }
    store::reset_time(&info["resetsAt"])
}

/// A chat's claude started under its Claude account (claude.py's claude_launch, with the profile the chat's meta
/// keeps; "": the CLI's own sign-in, nothing changed). A folder account's folder is its CLAUDE_CONFIG_DIR; a token
/// account's token goes on a pipe whose reading end only the child gets, nothing in its environment that would sign it
/// in otherwise. The reading end returned is the caller's to drop once the child's started.
pub(crate) fn claude_account(
    meta: &Value,
    command: &mut tokio::process::Command,
) -> std::io::Result<Option<crate::platform::TokenGuard>> {
    let profile = meta["profiles"]["claude"].as_str().unwrap_or_default();
    if profile.is_empty() {
        return Ok(None);
    }
    let failed = |e: StoreError| std::io::Error::other(said(&e));
    let launch = store::claude_launch(&BTreeMap::new(), profile).map_err(failed)?;
    for key in store::CLAUDE_KEYS {
        command.env_remove(key);
    }
    let Some((var, token)) = launch.token else {
        for key in store::FOLDER_KEYS {
            command.env_remove(key);
        }
        for (k, v) in launch.env {
            command.env(k, v);
        }
        return Ok(None);
    };
    #[cfg(unix)]
    {
        use std::os::fd::{FromRawFd, OwnedFd};
        let mut fds = [0; 2];
        // SAFETY: a pipe made here; both ends owned below.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        // (no other child started meanwhile gets it: close-on-exec, cleared in this one's child only)
        unsafe { libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC) };
        unsafe { libc::fcntl(fds[1], libc::F_SETFD, libc::FD_CLOEXEC) };
        let mut writer = std::fs::File::from(write);
        std::io::Write::write_all(&mut writer, token.as_bytes())?;
        drop(writer);
        let fd = fds[0];
        command.env(var, fd.to_string());
        // SAFETY: only fcntl, async-signal-safe, between fork and exec.
        unsafe {
            command.pre_exec(move || {
                libc::fcntl(fd, libc::F_SETFD, 0);
                Ok(())
            });
        }
        Ok(Some(read))
    }
    #[cfg(not(unix))]
    {
        // Windows doesn't support POSIX inherited FD token passing; pass the token via Claude's env var.
        let env_var = if var == "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR" {
            "ANTHROPIC_API_KEY"
        } else {
            "CLAUDE_CODE_OAUTH_TOKEN"
        };
        command.env(env_var, token);
        Ok(Some(()))
    }
}

/// agy's own sign-in for an Antigravity account (hostaccounts.py's _antigravity_sign_in): `agy acp --login` in a new
/// account's isolated folder (or the account's own: id), never the CLI's own keychain sign-in. What it says is told as
/// it comes (line); once it's done and a disposable session there says it's signed in, the account's kept.
pub(crate) fn antigravity_sign_in(
    host: &Host,
    conn: u64,
    msg: &Value,
    tx: &Sender,
) -> Result<(), StoreError> {
    let key = ("accounts", conn);
    if host
        .lock()
        .unwrap()
        .setup
        .running
        .get(&key)
        .is_some_and(Running::live)
    {
        finish(
            host,
            tx,
            msg,
            json!({"error": "this connection runs a sign-in already"}),
        );
        return Ok(());
    }
    let profile = msg["id"].as_str().unwrap_or_default().to_owned();
    let fresh = profile.is_empty();
    let name = if fresh {
        store::check_name("antigravity", msg["name"].as_str())?
    } else {
        String::new()
    };
    if let Some(dep) = crate::deps::missing("antigravity") {
        return Err(StoreError::Os(std::io::Error::other(crate::deps::say(
            &dep,
            "programs.antigravity",
        ))));
    }
    let directory = if fresh {
        store::make_folder("antigravity-")?
    } else {
        PathBuf::from(store::antigravity_home(&profile)?)
    };
    let directory = fs::canonicalize(&directory)
        .unwrap_or(directory)
        .to_string_lossy()
        .into_owned();
    let exe = crate::antigravity::exe().unwrap_or_else(|| PathBuf::from("agy"));
    let mut base: BTreeMap<String, String> = BTreeMap::new();
    no_browser(&mut base);
    let (args, mut env) = crate::antigravity::launch_spec(&exe, Some(&directory), &base, true);
    env.remove("DISPLAY");
    env.remove("WAYLAND_DISPLAY");
    let mut cmd = Command::new(&args[0]);
    cmd.args(&args[1..]).env_clear().envs(env);
    let (mut child, out) = match spawn_merged(&mut cmd, true) {
        Ok(started) => started,
        Err(e) => {
            if fresh {
                let _ = fs::remove_dir_all(&directory);
            }
            return Err(StoreError::Os(e));
        }
    };
    let done_flag = Arc::new(AtomicBool::new(false));
    host.lock()
        .unwrap()
        .setup
        .running
        .insert(key, running(&mut child, &done_flag));
    let (host, msg, tx) = (host.clone(), msg.clone(), tx.clone());
    std::thread::spawn(move || {
        let mut got = vec![];
        lines(out, |line| {
            let line = ESCAPES.replace_all(&line, "").trim().to_owned();
            if !line.is_empty() {
                got.push(line.clone());
                let _ = tx.send(crate::server::reply(
                    &msg,
                    "accounts",
                    json!({"what": "sign_in", "line": line}),
                ));
            }
        });
        let rc = child.wait().map(returncode).unwrap_or(-1);
        done_flag.store(true, Ordering::SeqCst);
        let ok = rc == 0 && crate::providers::antigravity_probe_home(Path::new(&directory));
        let mut who = profile.clone();
        if ok && fresh {
            match store::add("antigravity", Some(&name), &directory, None, None) {
                Ok(id) => who = id,
                Err(e) => {
                    let _ = fs::remove_dir_all(&directory);
                    return finish(&host, &tx, &msg, json!({"error": said(&e)}));
                }
            }
        } else if !ok && fresh {
            let _ = fs::remove_dir_all(&directory);
        } else if ok {
            forget_usage(&profile);
            let dir = host.lock().unwrap().dir.clone();
            forget_seen_limits(&dir, &profile);
        }
        if !ok {
            let why = got
                .iter()
                .rev()
                .find(|l| l.to_lowercase().starts_with("error"))
                .cloned()
                .unwrap_or_else(|| wording::say("subscriptions.antigravity_failed", &[]));
            return finish(&host, &tx, &msg, json!({"error": why}));
        }
        crate::providers::antigravity_signed_in(&host, &who);
        let shown = if name.is_empty() {
            store::account(&who).map_or(Value::Null, |a| a["name"].clone())
        } else {
            json!(name)
        };
        finish(&host, &tx, &msg, json!({"signed_in": true, "who": shown}));
    });
    Ok(())
}
