//! This host's subscription accounts for a head anywhere in the mesh (the accounts op), claude
//! auth login run here for a head elsewhere (login, login_code), and a chat's sign-in (ChatLogin), kept by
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
use baude_wire::types::{self as wire, AccountsProvider, AccountsWhat, ChatLoginMethod as Method, ChatLoginState as LoginState};
use baude_wire::Outgoing;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::access::Level;
use crate::{
    agentmsg::Said as AgentSaid,
    server::{Host, Sender, Server, send_on},
    state::{TranscriptFinder, now, number, os_text},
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

/// A store error.
pub(crate) fn said(e: &StoreError) -> String {
    match e {
        StoreError::Say(key) => wording::say(key, &[]),
        StoreError::Os(e) => os_text(e, None),
        StoreError::Sql(e) => e.to_string(),
    }
}

// ---- a chat's sign-in (ChatLogin), kept by the host

/// A chat's sign-ins as the host keeps them: one for each subscription (its usage key) the chat's been on. What a head's
/// shown is that of the subscription it's on now, so its card goes as the chat's moved to another, and is back if it's
/// moved back.
#[derive(Default)]
pub(crate) struct ChatLogins {
    of: BTreeMap<String, ChatLogin>,
    /// What its heads were told last.
    told: Option<wire::ChatLogin>,
    /// The subscription its agent was started on: what the agent says of its sign-in is that one's.
    runs_on: Option<String>,
    turns: u64,
    heard: bool,
}

/// A chat's sign-in to one subscription.
#[derive(Default)]
struct ChatLogin {
    login: Option<wire::ChatLogin>,
    before: Option<wire::ChatLogin>,
    signing: BTreeSet<(&'static str, u64)>,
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

/// A chat's sign-in as a connection's shown it: whose it is only to those that may read subscriptions.
fn shown(server: &Server, conn: u64, login: Option<&wire::ChatLogin>) -> Option<wire::ChatLogin> {
    let mut login = login?.clone();
    if login.who.clone().flatten().is_some() && !server.allowed(conn, Level::BaudeRead, None) {
        login.who = Some(None);
    }
    Some(login)
}

/// A chat's sign-in to a subscription (on, its usage key) now.
fn login_on<'a>(server: &'a mut Server, sid: &str, on: &str) -> &'a mut ChatLogin {
    server.setup.chat_logins.entry(sid.to_owned()).or_default().of.entry(on.to_owned()).or_default()
}

/// The usage key a chat's sign-in is kept by: its subscription's, or its program's for one on none.
fn login_key(meta: &crate::meta::SessionMeta) -> String {
    subscription(meta).unwrap_or_else(|| format!("{}/", crate::sessions::program(meta.model.as_deref())))
}

/// A chat's sign-in to the subscription it's on now told every head attached to it, if it isn't what they were told
/// last: as it changes, and as the chat's moved to another subscription.
pub(crate) fn tell(server: &mut Server, session: &crate::state::Session) {
    let sid = session.session_id();
    let Some(entry) = server.setup.chat_logins.get_mut(sid) else { return };
    let on = login_key(&session.meta);
    // (one that finished isn't news once the chat's on another)
    for (_, c) in entry.of.iter_mut().filter(|(key, _)| **key != on) {
        c.login = c.login.take().filter(|l| l.state != LoginState::SignedIn);
    }
    let login = entry.of.get(&on).and_then(|c| c.login.clone());
    if entry.told == login {
        return;
    }
    entry.told = login.clone();
    let viewers: Vec<u64> = session.viewers.keys().copied().collect();
    for conn in viewers {
        let told = wire::LoginState {
            session: sid.to_owned(),
            login: Some(shown(server, conn, login.as_ref())),
            ..Default::default()
        };
        server.send(conn, told);
    }
}

/// A chat's sign-in as attach's answer tells a head attaching (one that finished isn't news).
pub(crate) fn attached(server: &Server, conn: u64, session: &crate::state::Session) -> Option<wire::ChatLogin> {
    let on = login_key(&session.meta);
    let login = server.setup.chat_logins.get(session.session_id()).and_then(|c| c.of.get(&on)).and_then(|c| c.login.as_ref());
    if login.is_some_and(|l| l.state == LoginState::SignedIn) {
        return None;
    }
    shown(server, conn, login)
}

fn chat_of(server: &Server, conn: u64, session: Option<&str>) -> Option<String> {
    let sid = session.filter(|s| !s.is_empty())?;
    let s = server.sessions.get(sid)?;
    server.allowed(conn, Level::BaudeRead, Some(s)).then(|| sid.to_owned())
}

/// A sign-in that hasn't said anything yet.
fn unsaid() -> wire::ChatLogin {
    wire::ChatLogin { expired: Some(false), reason: Some(None), ..Default::default() }
}

/// What it was before, signing in again now.
fn signing_in(before: Option<&wire::ChatLogin>) -> wire::ChatLogin {
    wire::ChatLogin { state: LoginState::SigningIn, who: Some(None), ..before.cloned().unwrap_or_else(unsaid) }
}

/// tell, for a chat its host has at hand.
pub(crate) fn tell_login(server: &mut Server, sid: &str) {
    if let Some(session) = server.sessions.remove(sid) {
        tell(server, &session);
        server.sessions.insert(sid.to_owned(), session);
    }
}

/// A chat's agent started: on the subscription the chat's on now.
pub(crate) fn agent_started(server: &mut Server, session: &crate::state::Session) {
    let on = login_key(&session.meta);
    server.setup.chat_logins.entry(session.session_id().to_owned()).or_default().runs_on = Some(on);
}

/// A subscription (its usage key) signed in to: no chat's asked to sign in to it any more. The agents that run on it
/// have the sign-in they were started with: others are started, with their chats' next messages (now for those that were
/// refused for it; for the rest, only as its token's another, and once nothing they run would be lost).
fn signed_in_to(server: &mut Server, on: &str, token: bool) {
    let asks = |l: &Option<wire::ChatLogin>| l.as_ref().is_some_and(|l| matches!(l.state, LoginState::Needed | LoginState::Failed));
    let mut asked = vec![];
    for (sid, c) in &mut server.setup.chat_logins {
        if token
            && c.runs_on.as_deref() == Some(on)
            && let Some(s) = server.sessions.get_mut(sid).filter(|s| s.process.is_some())
        {
            s.tools_changed = true;
        }
        let Some(c) = c.of.get_mut(on) else { continue };
        if asks(&c.before) {
            // (one with a sign-in of its own going on: not asked again if that's cancelled)
            c.before = None;
        }
        if asks(&c.login) {
            c.login = None;
            asked.push(sid.clone());
        }
    }
    for sid in asked {
        login_changed(server, &sid, on);
        tell_login(server, &sid);
    }
}

/// A chat's agent, if it runs on a subscription just signed in to (on), changed for another with its next message.
fn login_changed(server: &mut Server, sid: &str, on: &str) {
    if server.setup.chat_logins.get(sid).is_some_and(|c| c.runs_on.as_deref() == Some(on))
        && let Some(s) = server.sessions.get_mut(sid)
    {
        s.login_changed = s.process.is_some();
    }
}

/// An account removed: no chat's asked to sign in to it.
fn sign_in_gone(server: &mut Server, on: &str) {
    let logins = &mut server.setup.chat_logins;
    let had: Vec<String> = logins.iter_mut().filter_map(|(sid, c)| c.of.remove(on).map(|_| sid.clone())).collect();
    for sid in had {
        tell_login(server, &sid);
    }
}

/// A sign-in to a subscription (on, its usage key: not always the one the chat's on) begun for a chat.
fn began(server: &mut Server, sid: Option<&str>, key: (&'static str, u64), on: &str) {
    let Some(sid) = sid.filter(|s| server.sessions.contains_key(*s)) else {
        return;
    };
    let c = login_on(server, sid, on);
    if c.signing.is_empty() {
        c.before = c.login.clone().filter(|l| l.state != LoginState::SigningIn);
    }
    c.signing.insert(key);
    c.login = Some(signing_in(c.before.as_ref()));
    tell_login(server, sid);
}

fn ended(
    server: &mut Server,
    sid: Option<&str>,
    key: (&'static str, u64),
    on: &str,
    who: Option<String>,
    why: Option<String>,
    signed_in: bool,
) {
    let Some(sid) = sid.filter(|s| server.sessions.contains_key(*s)) else {
        return;
    };
    let c = server.setup.chat_logins.entry(sid.to_owned()).or_default();
    let told = &mut c.told;
    let c = c.of.entry(on.to_owned()).or_default();
    if c.signing.contains(&key) && c.signing.len() > 1 {
        // (another's going on: said again, for the head whose own this was)
        *told = None;
    }
    c.signing.remove(&key);
    if signed_in {
        c.before = Some(wire::ChatLogin { state: LoginState::SignedIn, who: Some(who), ..unsaid() });
        c.login = c.before.clone();
        login_changed(server, sid, on);
        return tell_login(server, sid);
    }
    if !c.signing.is_empty() {
        c.login = Some(match &c.before {
            Some(b) if b.state == LoginState::SignedIn => b.clone(),
            before => signing_in(before.as_ref()),
        });
        return tell_login(server, sid);
    }
    let before = c.before.take();
    c.login = match why {
        Some(why) => Some(wire::ChatLogin {
            state: LoginState::Failed,
            expired: Some(false),
            reason: Some(Some(why)),
            who: Some(None),
            ..Default::default()
        }),
        None => before,
    };
    tell_login(server, sid);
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

/// The error of a message of claude's that signing in again would fix, or None.
fn login_error(said: &AgentSaid) -> Option<String> {
    if said.is("result") {
        let text = said.result_str().unwrap_or_default();
        return (said.is_error_true() && needs_login(text)).then(|| text.to_owned());
    }
    if !said.is("assistant") || said.parent().is_some() {
        return None;
    }
    let auth = said.error.as_deref() == Some("authentication_failed");
    let synthetic = said.message.as_ref().and_then(|m| m.model.as_deref()) == Some("<synthetic>");
    if !(said.is_api_error || said.is_api_error_message || synthetic || auth) {
        return None;
    }
    let text: String =
        said.blocks().iter().filter(|c| c.is("text")).filter_map(|c| c.text.as_deref()).collect::<String>().trim().to_owned();
    if auth || needs_login(&text) {
        if text.is_empty() {
            return said.error.clone();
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

fn asked(error: &str, turn: u64) -> wire::ChatLogin {
    let reason = reason(error);
    wire::ChatLogin {
        state: LoginState::Needed,
        expired: Some(EXPIRED.is_match(error)),
        reason: Some((!reason.is_empty()).then_some(reason)),
        who: Some(None),
        turn: Some((turn as i64).into()),
        ..Default::default()
    }
}

/// What a chat's claude said, as it moves the chat's sign-in: a reply or result saying it failed
/// for want of signing in makes it needed; a turn that ends well ends it.
/// (session: the chat, taken out of the server's as its agent's heard: its heads are told by it, not looked up)
pub(crate) fn heard(server: &mut Server, session: &crate::state::Session, said: &AgentSaid) {
    if !(said.is("assistant") || said.is("result")) || said.parent().is_some() {
        return;
    }
    let error = login_error(said);
    let chat = server.setup.chat_logins.entry(session.session_id().to_owned()).or_default();
    let c = chat.of.entry(chat.runs_on.clone().unwrap_or_else(|| login_key(&session.meta))).or_default();
    if let Some(error) = error {
        if !chat.heard {
            chat.turns += 1;
            chat.heard = true;
        }
        let login = asked(&error, chat.turns);
        if c.signing.is_empty() {
            c.login = Some(login);
        } else {
            c.before = Some(login);
        }
    } else if said.is("result") && !said.is_error_true() && c.signing.is_empty() {
        (c.login, c.before) = (None, None);
    }
    if said.is("result") {
        chat.heard = false;
    }
    tell(server, session);
}

// ---- running a sign-in's program

/// cmd started with its stdout and stderr on one pipe, and that pipe's reading end.
fn spawn_merged(cmd: &mut Command, stdin: bool) -> std::io::Result<(Child, std::io::PipeReader)> {
    let (read, write) = std::io::pipe()?;
    let write2 = write.try_clone()?;
    cmd.stdout(Stdio::from(write)).stderr(Stdio::from(write2));
    cmd.stdin(if stdin { Stdio::piped() } else { Stdio::null() });
    let child = cmd.spawn()?;
    cmd.stdout(Stdio::null()).stderr(Stdio::null()); // (the Command's write ends closed here)
    Ok((child, read))
}

/// Lines split at \n, \r\n or \r, each without its line break.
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

/// A process's exit code (-N for signal N).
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

/// What claude auth status --json says (its fields read here).
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthStatus {
    #[serde(default)]
    logged_in: bool,
    email: Option<String>,
    auth_method: Option<String>,
    org_name: Option<String>,
    subscription_type: Option<String>,
}

/// claude auth status --json, or as signed out (it failed).
fn auth_status(exe: &Path, env: &BTreeMap<String, String>) -> AuthStatus {
    let out = Command::new(exe)
        .args(["auth", "status", "--json"])
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    out.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default()
}

/// Whose a signed-in claude is, as its card says it (None: it isn't signed in).
fn signed_in_as(status: &AuthStatus) -> Option<String> {
    if !status.logged_in {
        return None;
    }
    let given = |v: &Option<String>| v.as_deref().filter(|t| !t.is_empty()).map(str::to_owned);
    let who = given(&status.email).or_else(|| given(&status.auth_method)).unwrap_or_else(|| "your account".into());
    let extra: Vec<String> = [&status.org_name, &status.subscription_type].into_iter().filter_map(given).collect();
    Some(if extra.is_empty() { who } else { format!("{who} ({})", extra.join(" · ")) })
}

fn no_browser(env: &mut BTreeMap<String, String>) {
    env.insert("BROWSER".into(), "true".into());
}

// ---- the login and login_code ops

pub(crate) fn login(host: &Host, server: &mut Server, conn: u64, asked: &wire::Login) -> Option<Outgoing> {
    let key = ("login", conn);
    let req = asked.req.clone();
    if server.setup.running.get(&key).is_some_and(Running::live) {
        return Some(crate::server::failed(req, "this connection runs a sign-in already").into());
    }
    let failed =
        |why: String| Outgoing::from(wire::LoginEnd { req: req.clone(), code: Some(None), why: Some(why), ..Default::default() });
    let sid = chat_of(server, conn, asked.session.as_ref().and_then(|s| s.as_deref()));
    // (the CLI's own sign-in, whatever account the chat's on)
    let on = store::usage_key("claude", "");
    if let Some(dep) = crate::deps::missing("claude") {
        let why = crate::deps::say(&dep, "report.claude");
        ended(server, sid.as_deref(), key, &on, None, Some(why.clone()), false);
        return Some(failed(why));
    }
    let exe = claude_cli().unwrap_or_else(|| PathBuf::from("claude"));
    let mut env = claude_env();
    no_browser(&mut env);
    let mut cmd = Command::new(&exe);
    cmd.args(["auth", "login"]).args(asked.args.iter().flatten()).env_clear().envs(&env);
    let (mut child, out) = match spawn_merged(&mut cmd, true) {
        Ok(x) => x,
        Err(e) => {
            let why = format!("couldn't start claude: {}", os_text(&e, Some(&exe)));
            ended(server, sid.as_deref(), key, &on, None, Some(why.clone()), false);
            return Some(failed(why));
        }
    };
    let done = Arc::new(AtomicBool::new(false));
    server.setup.running.insert(key, running(&mut child, &done));
    eprintln!("baude-server: claude auth login started for a head elsewhere");
    began(server, sid.as_deref(), key, &on);
    let (host, tx) = (host.clone(), server.connections[&conn].tx.clone());
    std::thread::spawn(move || {
        let mut said_lines: Vec<String> = vec![];
        lines(out, |line| {
            let text = ESCAPES.replace_all(&line, "").replace(PROMPT, "");
            let text = text.trim().to_owned();
            send_on(&tx, wire::LoginSaid { req: req.clone(), line, ..Default::default() });
            if !text.is_empty() && !text.starts_with("Opening browser") && !text.contains("https://") {
                said_lines.push(text);
            }
        });
        let code = child.wait().map(returncode).unwrap_or(-1);
        done.store(true, Ordering::SeqCst);
        let who = if code == 0 { signed_in_as(&auth_status(&exe, &env)) } else { None };
        send_on(
            &tx,
            wire::LoginEnd { req: req.clone(), code: Some(Some(code.into())), who: Some(who.clone()), ..Default::default() },
        );
        let mut server = host.lock().unwrap();
        let gone = !server.connections.contains_key(&conn);
        if code == 0 {
            ended(&mut server, sid.as_deref(), key, &on, who, None, true);
            return signed_in_to(&mut server, &on, false);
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
        ended(&mut server, sid.as_deref(), key, &on, None, why, false);
    });
    None
}

pub(crate) fn login_code(server: &mut Server, conn: u64, asked: &wire::LoginCode) -> Option<Outgoing> {
    if let Some(r) = server.setup.running.get(&("login", conn)).filter(|r| r.live())
        && let Some(stdin) = &r.stdin
    {
        let _ = stdin.send(format!("{}\n", asked.code.trim()));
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
        store::account(profile).map_or_else(|| provider.to_owned(), |a| a.provider)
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

/// One window of a subscription's limits as claude says it: how much is used, and when it resets.
#[derive(Deserialize)]
struct Window {
    utilization: f64,
    #[serde(default, alias = "resetsAt", deserialize_with = "resets")]
    resets_at: Option<f64>,
}

/// When a window resets, as claude says it: an ISO time, or seconds or milliseconds since 1970 (store::reset_time
/// reads either); none for anything else.
fn resets<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(store::reset_time(&Value::deserialize(d)?))
}

/// The limits of a subscription that's used windows, by name, as claude says them (an object of windows): each that
/// reads as one.
fn windows<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Limit>, D::Error> {
    let said = Value::deserialize(d)?;
    Ok(said
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, w)| {
            let w = Window::deserialize(w).ok()?;
            Some((name.clone(), w.utilization, w.resets_at))
        })
        .collect())
}

/// The subscription's limits as Claude Code's get_usage says them without a turn; None where it can't say.
fn claude_plan_usage(profile: &str) -> Result<Option<Vec<Limit>>, StoreError> {
    /// What claude's asked (its control protocol's get_usage).
    #[derive(Serialize)]
    struct Asked {
        r#type: &'static str,
        request_id: &'static str,
        request: GetUsage,
    }
    #[derive(Serialize)]
    struct GetUsage {
        subtype: &'static str,
        skip_behaviors: bool,
    }
    /// A line it answers with: its control response, if it is one.
    #[derive(Deserialize)]
    struct Line {
        response: Option<Answered>,
    }
    #[derive(Deserialize)]
    struct Answered {
        request_id: Option<String>,
        #[serde(default)]
        response: Usage,
    }
    #[derive(Default, Deserialize)]
    struct Usage {
        #[serde(default, deserialize_with = "windows")]
        rate_limits: Vec<Limit>,
    }
    if !profile.is_empty() && store::account(profile).is_none_or(|a| a.kind != "folder") {
        return Ok(None);
    }
    let launch = store::claude_launch(&claude_env(), profile)?;
    let exe = claude_cli().unwrap_or_else(|| PathBuf::from("claude"));
    let cwd = tempfile_dir()?;
    let mut request = serde_json::to_vec(&Asked {
        r#type: "control_request",
        request_id: "usage",
        request: GetUsage { subtype: "get_usage", skip_behaviors: true },
    })
    .expect("a usage request encodes");
    request.push(b'\n');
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
            let _ = stdin.write_all(&request);
        }
        let out = wait_output(child, Duration::from_secs(25))?;
        for line in String::from_utf8_lossy(&out).lines() {
            let Ok(Line { response: Some(answered) }) = serde_json::from_str::<Line>(line) else {
                continue;
            };
            if answered.request_id.as_deref() == Some("usage") {
                let found = answered.response.rate_limits;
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

/// A child's stdout, waited for till timeout (then killed, an error).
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

/// Limits as a usage answer says them.
fn limits_json(limits: &[Limit]) -> Vec<wire::UsageLimit> {
    limits
        .iter()
        .map(|(name, percent, resets)| {
            let words = name.replace('_', " ").to_lowercase();
            let mut chars = words.chars();
            let cap = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
            wire::UsageLimit {
                name: cap,
                key: Some(name.clone()),
                percent: number(round1(*percent)),
                resets: resets.map(number),
            }
        })
        .collect()
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

// ---- usage_seen.json: each subscription's limits as its chats' turns said them

/// A limit's window as a turn last said it (usage_seen.json's).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Seen {
    percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resets: Option<f64>,
    #[serde(default)]
    seen: f64,
}

/// usage_seen.json: each subscription's windows, by name.
type SeenFile = BTreeMap<String, BTreeMap<String, Seen>>;

fn seen_file(dir: &Path) -> SeenFile {
    fs::read(dir.join(SEEN_FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

static SEEN_GUARD: Mutex<()> = Mutex::new(());

fn update_seen(
    dir: &Path,
    key: &str,
    change: impl FnOnce(BTreeMap<String, Seen>) -> Option<BTreeMap<String, Seen>>,
) {
    let _guard = SEEN_GUARD.lock().unwrap();
    let mut kept = seen_file(dir);
    let mine = kept.get(key).cloned().unwrap_or_default();
    match change(mine) {
        None if !kept.contains_key(key) => return,
        None => {
            kept.remove(key);
        }
        Some(m) => {
            kept.insert(key.to_owned(), m);
        }
    }
    let _ = crate::state::write_json_indented(&dir.join(SEEN_FILE), &kept);
}

/// What a claude chat's rate_limit_event says of its subscription's limits (its fields read here).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RateLimits {
    rate_limit_type: Option<String>,
    status: Option<String>,
    is_using_overage: Option<bool>,
    overage_in_use: Option<bool>,
    #[serde(default, deserialize_with = "windows")]
    unified_windows: Vec<Limit>,
    /// The window rate_limit_type names: these are its.
    utilization: Option<f64>,
    #[serde(default, deserialize_with = "resets")]
    resets_at: Option<f64>,
}

/// A claude chat's rate_limit_event kept for usage key key; whether it says the subscription's exhausted.
pub(crate) fn note_limits(dir: &Path, key: &str, info: &RateLimits) -> bool {
    let kind = info.rate_limit_type.as_deref();
    let spent = info.status.as_deref() == Some("rejected") && !kind.is_some_and(|k| k.starts_with("seven_day_"))
        || info.is_using_overage == Some(true)
        || info.overage_in_use == Some(true);
    let mut found: BTreeMap<String, (f64, Option<f64>)> = BTreeMap::new();
    let mut said: Vec<(String, f64, Option<f64>)> = info.unified_windows.clone();
    if let (Some(k), Some(used)) = (kind, info.utilization) {
        said.push((k.to_owned(), used, info.resets_at));
    }
    for (name, used, resets) in said {
        if name.contains("overage") || found.contains_key(&name) {
            continue;
        }
        found.insert(name, (round1(used * 100.0), resets));
    }
    if found.is_empty() {
        return spent;
    }
    let at = now();
    update_seen(dir, key, |mut mine| {
        for (name, (percent, resets)) in found {
            mine.insert(name, Seen { percent, resets, seen: at });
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
    let found = limits
        .iter()
        .map(|(name, percent, resets)| (name.clone(), Seen { percent: round1(*percent), resets: *resets, seen: at }))
        .collect();
    update_seen(dir, key, |_| Some(found));
}

fn forget_seen_limits(dir: &Path, key: &str) {
    update_seen(dir, key, |_| None);
}

/// A subscription's limits as its chats' turns last said them, and when the latest was seen.
pub(crate) fn seen_limits(dir: &Path, key: &str) -> Option<(Vec<Limit>, f64)> {
    let mine = seen_file(dir).remove(key)?;
    if mine.is_empty() {
        return None;
    }
    const ORDER: [&str; 6] = ["five_hour", "seven_day", "gemini_5_hour", "gemini_7_day", "claude_gpt_5_hour", "claude_gpt_7_day"];
    let mut names: Vec<&String> = mine.keys().collect();
    names.sort_by_key(|n| (ORDER.iter().position(|o| o == n).unwrap_or(ORDER.len()), n.to_string()));
    let at = now();
    let limits = names
        .iter()
        .map(|name| {
            let w = &mine[*name];
            let gone = w.resets.is_some_and(|r| r <= at);
            ((*name).clone(), if gone { 0.0 } else { w.percent }, if gone { None } else { w.resets })
        })
        .collect();
    let latest = mine.values().map(|w| w.seen).reduce(f64::max).unwrap_or(0.0);
    Some((limits, latest))
}

// ---- the accounts op

/// An accounts answer: what it says (an error, a sign-in's line or end, usage…), and with most the accounts as they
/// are (with_state).
type Said = wire::AccountsReply;

fn failed(why: impl Into<String>) -> Said {
    Said { error: Some(why.into()), ..Default::default() }
}

/// What every answer but a sign-in's lines carries: the accounts and defaults as they are, and the rest.
fn with_state(host: &Host, out: Said) -> Said {
    let missing: BTreeMap<String, wire::Dep> = ["codex", "antigravity"]
        .into_iter()
        .filter_map(|p| crate::deps::missing(p).map(|dep| (p.to_owned(), dep)))
        .collect();
    let ag_cli = !missing.contains_key("antigravity") && crate::providers::antigravity_cli_signed_in(host);
    let ag_pending = !missing.contains_key("antigravity") && crate::providers::antigravity_cli_pending(host);
    let last = last_usage()
        .into_iter()
        .map(|(k, (read, limits))| {
            (k, wire::UsageReading { read: (read.round_ties_even() as i64).into(), usage: limits_json(&limits) })
        })
        .collect();
    let switches = store::switches();
    let listing = store::listing();
    let ag_keys = ag_cli
        .then(|| store::ANTIGRAVITY_CLI.to_owned())
        .into_iter()
        .chain(listing.iter().filter(|a| a.provider == "antigravity").map(|a| a.id.clone()));
    let ag_usage = ag_keys
        .filter_map(|key| {
            let profile = if key == store::ANTIGRAVITY_CLI { "" } else { key.as_str() };
            store::antigravity_usage(profile).map(|found| (key.clone(), found.listed()))
        })
        .collect();
    let switched = |which: fn(&(bool, bool)) -> bool| -> Vec<String> {
        switches.iter().filter(|(_, s)| which(s)).map(|(k, _)| k.clone()).collect()
    };
    Said {
        accounts: Some(listing.iter().filter_map(store::Account::shown).collect()),
        defaults: Some(store::defaults()),
        claude_cli: Some(claude_cli().is_some()),
        antigravity_cli: Some(ag_cli),
        antigravity_cli_pending: Some(ag_pending),
        missing: Some(missing),
        last_usage: Some(last),
        codex_usage: Some(true),
        antigravity_usage: Some(ag_usage),
        disabled: Some(switched(|s| s.0)),
        auto_disable: Some(switched(|s| s.1)),
        auto_resume: Some(store::auto_resume().into_iter().collect()),
        ..out
    }
}

/// An answer to a, as sent.
fn sent(a: &wire::Accounts, said: Said) -> Said {
    let what = Some(crate::state::tag(&a.what)).filter(|w| !w.is_empty());
    Said { req: a.req.clone(), what, ..said }
}

/// An accounts request, answered on a blocking task of its own.
pub(crate) fn accounts(host: &Host, server: &mut Server, conn: u64, a: &wire::Accounts) -> Option<Outgoing> {
    let tx: Sender = server.connections[&conn].tx.clone();
    match a.what {
        AccountsWhat::Code => {
            if let Some(r) = server.setup.running.get(&("accounts", conn)).filter(|r| r.live())
                && let (Some(stdin), Some(code)) = (&r.stdin, a.code.as_deref().map(str::trim).filter(|c| !c.is_empty()))
            {
                let _ = stdin.send(format!("{code}\n"));
            }
            return None;
        }
        AccountsWhat::Callback => {
            callback(server, conn, a, tx);
            return None;
        }
        _ => {}
    }
    let (host, a) = (host.clone(), a.clone());
    tokio::task::spawn_blocking(move || answer(&host, conn, &a, &tx));
    None
}

fn answer(host: &Host, conn: u64, a: &wire::Accounts, tx: &Sender) {
    let what = a.what;
    let provider = a.provider.map(|p| match p {
        AccountsProvider::Claude => "claude",
        AccountsProvider::Codex => "codex",
        AccountsProvider::Antigravity => "antigravity",
    });
    let profile = a.id.clone().unwrap_or_default();
    let name = a.name.as_deref();
    fn given(v: &Option<String>) -> Option<&str> {
        v.as_deref().filter(|v| !v.is_empty())
    }
    let dir = host.fixed.dir.clone();
    let key_of = |profile: &str| {
        let p = store::account(profile).map_or_else(|| provider.unwrap_or("claude").to_owned(), |a| a.provider);
        store::usage_key(&p, profile)
    };
    // (Ok(true): answered already, by a task of its own or a sign-in's end)
    let result: Result<bool, StoreError> = (|| {
        match what {
            AccountsWhat::List => {}
            AccountsWhat::Add => {
                if provider == Some("claude") && let Some(folder) = given(&a.folder) {
                    let folder = signed_in_folder(folder)?;
                    store::add("claude", name, &folder, Some("folder"), None)?;
                } else if provider == Some("claude") {
                    let token = store::check_token(a.token.as_deref())?;
                    store::add("claude", name, &token, None, None)?;
                } else if provider == Some("antigravity") && let Some(home) = given(&a.home) {
                    let home = signed_in_antigravity_home(home)?;
                    let id = store::add("antigravity", name, &home, None, None)?;
                    crate::providers::antigravity_signed_in(host, &id);
                } else if let Some(home) = given(&a.home) {
                    let home = signed_in_home(home)?;
                    store::add("codex", name, &home, None, None)?;
                } else if a.token.is_some() {
                    store::add_codex_key(name, a.token.as_deref())?;
                } else {
                    return Err(StoreError::Say("subscriptions.not_chatgpt"));
                }
            }
            AccountsWhat::Rename => store::rename(&profile, name)?,
            AccountsWhat::Token => {
                store::replace_token(&profile, a.token.as_deref())?;
                let mut server = host.lock().unwrap();
                let sid = chat_of(&server, conn, a.session.as_deref());
                let on = key_of(&profile);
                ended(&mut server, sid.as_deref(), ("token", conn), &on, None, None, true);
                signed_in_to(&mut server, &on, true);
            }
            AccountsWhat::Remove => {
                carry_leaving(host, &profile);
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
                sign_in_gone(&mut host.lock().unwrap(), &store::usage_key(&provider, &profile));
                if removed.is_some_and(|r| r.provider == "antigravity")
                    && store::selected("antigravity").is_empty()
                    && !crate::providers::antigravity_cli_signed_in(host)
                    && let Some(first) = store::listing()
                        .into_iter()
                        .find(|a| a.provider == "antigravity")
                {
                    account_kept(&mut host.lock().unwrap(), "antigravity", &first.id);
                }
            }
            AccountsWhat::Disable | AccountsWhat::AutoDisable => {
                let key = key_of(&profile);
                let on = a.on == Some(true);
                if what == AccountsWhat::Disable {
                    store::set_switch(&key, Some(on), None)?;
                } else {
                    store::set_switch(&key, None, Some(on))?;
                }
                let off = what == AccountsWhat::Disable && on;
                let mut server = host.lock().unwrap();
                if off {
                    subscription_disabled(&mut server, &key);
                } else {
                    crate::hostresume::switched(&mut server);
                }
            }
            AccountsWhat::AutoResume => {
                store::set_auto_resume(&key_of(&profile), a.on == Some(true))?;
                crate::hostresume::switched(&mut host.lock().unwrap());
            }
            AccountsWhat::Use => use_account(host, a.session.as_deref().unwrap_or_default(), &profile)?,
            AccountsWhat::Usage => {
                usage_answer(host, a, tx);
                return Ok(true);
            }
            AccountsWhat::SignIn => {
                let of = store::account(&profile).map(|a| a.provider);
                if provider == Some("claude") || of.as_deref() == Some("claude") {
                    return claude_sign_in(host, conn, a, tx).map(|_| true);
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
                    return antigravity_sign_in(host, conn, a, tx)
                        .map(|_| true);
                }
                return codex_sign_in(host, conn, a, tx).map(|_| true);
            }
            AccountsWhat::Code | AccountsWhat::Callback => {}
        }
        Ok(false)
    })();
    match result {
        Ok(true) => {}
        Ok(false) => finish(host, tx, a, Said::default()),
        Err(e) => finish(host, tx, a, failed(said(&e))),
    }
}

/// The accounts reply with the state, for a request answered later (usage, a sign-in's end).
fn finish(host: &Host, tx: &Sender, a: &wire::Accounts, said: Said) {
    send_on(&tx, sent(a, with_state(host, said)));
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
fn usage_answer(host: &Host, a: &wire::Accounts, tx: &Sender) {
    let dir = host.fixed.dir.clone();
    let profile = a.id.as_deref().unwrap_or_default();
    let mut provider = match a.provider {
        Some(AccountsProvider::Codex) => "codex",
        Some(AccountsProvider::Antigravity) => "antigravity",
        _ => "claude",
    }
    .to_owned();
    if let Some(account) = store::account(profile) {
        provider = account.provider;
    }
    let done = |said: Said| finish(host, tx, a, said);
    let at = |at: f64| Some(serde_json::Number::from(at.round_ties_even() as i64));
    if provider == "antigravity" {
        let key = store::usage_key("antigravity", profile);
        let limits = plan_usage(profile, &provider).ok().flatten();
        let tracked = Some(store::antigravity_usage(profile).map(|u| u.tracked()));
        if let Some(limits) = limits {
            note_quota(&dir, &key, &limits);
            exhausted_now(host, &key, &limits, "antigravity");
            return done(Said { usage: Some(Some(limits_json(&limits))), tracked, ..Default::default() });
        }
        if let Some((limits, seen)) = seen_limits(&dir, &key) {
            return done(Said { usage: Some(Some(limits_json(&limits))), as_of: at(seen), tracked, ..Default::default() });
        }
        return done(Said { usage: Some(None), tracked, ..Default::default() });
    }
    if !profile.is_empty() && store::api_key(profile) {
        return done(Said { usage: Some(None), api_key: Some(true), ..Default::default() });
    }
    let limits = match plan_usage(profile, &provider) {
        Ok(l) => l,
        Err(StoreError::Say(key)) if key == "subscriptions.codex_signed_out" => {
            return done(failed(wording::say(key, &[])));
        }
        Err(_) => {
            let key = if provider == "codex" { "subscriptions.codex_usage_failed" } else { "subscriptions.usage_failed" };
            return done(failed(wording::say(key, &[])));
        }
    };
    let key = store::usage_key(&provider, profile);
    match limits {
        None if provider == "claude" && store::account(profile).is_some_and(|a| a.kind == "token") => {
            match seen_limits(&dir, &key) {
                None => done(Said { usage: Some(None), after_turn: Some(true), ..Default::default() }),
                Some((limits, seen)) => {
                    done(Said { usage: Some(Some(limits_json(&limits))), as_of: at(seen), ..Default::default() })
                }
            }
        }
        None => done(Said { usage: Some(None), ..Default::default() }),
        Some(limits) => {
            exhausted_now(host, &key, &limits, &provider);
            done(Said { usage: Some(Some(limits_json(&limits))), ..Default::default() })
        }
    }
}

/// A CODEX_HOME's auth.json (its fields read here).
#[derive(Default, Deserialize)]
struct CodexAuth {
    auth_mode: Option<String>,
    tokens: Option<CodexTokens>,
}

#[derive(Default, Deserialize)]
struct CodexTokens {
    access_token: Option<String>,
    id_token: Option<String>,
}

fn codex_auth(dir: &Path) -> Option<CodexAuth> {
    serde_json::from_slice(&fs::read(dir.join("auth.json")).ok()?).ok()
}

fn signed_in_home(location: &str) -> Result<String, StoreError> {
    let dir = crate::state::real(&store::expand(location.trim()));
    let signed_in = codex_auth(&dir).is_some_and(|auth| {
        auth.auth_mode.as_deref().is_none_or(|m| m == "chatgpt")
            && auth.tokens.and_then(|t| t.access_token).is_some_and(|t| !t.is_empty())
    });
    if !signed_in {
        return Err(StoreError::Say("subscriptions.not_chatgpt"));
    }
    Ok(dir.to_string_lossy().into_owned())
}

fn signed_in_folder(location: &str) -> Result<String, StoreError> {
    let folder = crate::state::real(&store::expand(location.trim()));
    let exe = claude_cli().ok_or(StoreError::Say("subscriptions.no_claude"))?;
    let env = store::folder_env(&claude_env(), &folder.to_string_lossy());
    if !folder.is_dir() || !auth_status(&exe, &env).logged_in {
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
fn claude_sign_in(host: &Host, conn: u64, a: &wire::Accounts, tx: &Sender) -> Result<(), StoreError> {
    let key = ("accounts", conn);
    if host
        .lock()
        .unwrap()
        .setup
        .running
        .get(&key)
        .is_some_and(Running::live)
    {
        finish(host, tx, a, failed("this connection runs a sign-in already"));
        return Ok(());
    }
    let exe = claude_cli().ok_or(StoreError::Say("subscriptions.no_claude"))?;
    let given = a.id.as_deref().unwrap_or_default();
    let fresh = given.is_empty();
    let name = if fresh {
        store::check_name("claude", a.name.as_deref())?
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
        let sid = chat_of(&server, conn, a.session.as_deref());
        began(&mut server, sid.as_deref(), key, &store::usage_key("claude", &profile));
        sid
    };
    let (host, a, tx) = (host.clone(), a.clone(), tx.clone());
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
                send_on(&tx, sent(&a, Said { line: Some(line), ..Default::default() }));
            }
        });
        let code = child.wait().map(returncode).unwrap_or(-1);
        done_flag.store(true, Ordering::SeqCst);
        let who = if code == 0 { signed_in_as(&auth_status(&exe, &env)) } else { None };
        let on = store::usage_key("claude", &profile);
        let discard = || {
            if code == 0 {
                sign_out(&folder);
            }
            let _ = fs::remove_dir_all(&folder);
        };
        let said = match &who {
            None => {
                if fresh {
                    discard();
                }
                let failed_line = got.iter().rev().find(|x| {
                    let l = x.to_lowercase();
                    l.starts_with("login failed") || l.starts_with("error")
                });
                failed(failed_line.cloned().unwrap_or_else(|| match got.last() {
                    Some(last) if code != -15 && code != 130 => last.clone(),
                    _ => wording::say("subscriptions.claude_failed", &[]),
                }))
            }
            Some(_) if fresh => match store::add("claude", Some(&name), &folder, Some("folder"), Some(&profile)) {
                Ok(_) => Said { signed_in: Some(true), who: Some(who.clone()), ..Default::default() },
                Err(e) => {
                    discard();
                    failed(said(&e))
                }
            },
            Some(_) => {
                forget_usage(&profile);
                Said { signed_in: Some(true), who: Some(who.clone()), ..Default::default() }
            }
        };
        if let Some(sid) = sid.as_deref() {
            let mut server = host.lock().unwrap();
            let cancelled = !server.connections.contains_key(&conn) || code == -15 || code == 130;
            let signed_in = said.signed_in == Some(true);
            let why = (!cancelled && !signed_in)
                .then(|| said.error.clone().unwrap_or_else(|| wording::say("subscriptions.claude_failed", &[])));
            ended(&mut server, Some(sid), key, &on, said.who.clone().flatten(), why, signed_in);
        }
        if said.signed_in == Some(true) {
            signed_in_to(&mut host.lock().unwrap(), &on, false);
        }
        finish(&host, &tx, &a, said);
    });
    Ok(())
}

fn uuid_hex() -> String {
    crate::state::new_id().replace('-', "")
}

/// codex login into a new profile folder or an account's own: the browser's way, or the device code's.
fn codex_sign_in(host: &Host, conn: u64, a: &wire::Accounts, tx: &Sender) -> Result<(), StoreError> {
    let key = ("accounts", conn);
    if host
        .lock()
        .unwrap()
        .setup
        .running
        .get(&key)
        .is_some_and(Running::live)
    {
        finish(host, tx, a, failed("this connection runs a sign-in already"));
        return Ok(());
    }
    let given = a.id.clone().unwrap_or_default();
    let fresh = given.is_empty();
    if fresh && a.name.as_deref().unwrap_or_default().trim().is_empty() {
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
    let method = if a.method == Some(wire::AccountsMethod::Device) { Method::Device } else { Method::Browser };
    let started = run_codex_login(
        host.clone(),
        conn,
        a.clone(),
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
    a: wire::Accounts,
    tx: Sender,
    directory: String,
    fresh: bool,
    method: Method,
) -> std::io::Result<()> {
    let exe = crate::codex::exe().unwrap_or_else(|| PathBuf::from("codex"));
    let mut cmd = Command::new(&exe);
    cmd.args(["-c", "cli_auth_credentials_store=\"file\"", "login"]);
    if method == Method::Device {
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
    let login = move |state: LoginState| wire::ChatLogin { state, method: Some(method), ..Default::default() };
    send_on(&tx, sent(&a, Said { login: Some(login(LoginState::SigningIn)), ..Default::default() }));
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
                port = if method == Method::Browser {
                    callback_port(&p)
                } else {
                    None
                };
                page = Some(p);
            } else if method == Method::Device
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
                let login = wire::ChatLogin {
                    url: Some(p.clone()),
                    code: code.clone(),
                    port: port.map(|port| i64::from(port).into()),
                    opened: port.map(|_| cfg!(target_os = "macos")),
                    ..login(LoginState::SigningIn)
                };
                send_on(&tx, sent(&a, Said { login: Some(login), ..Default::default() }));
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
            && method == Method::Browser
            && got.iter().any(|x| x.contains("already in use"))
            && !gone
            && rc != -15
            && rc != 130
        {
            match run_codex_login(
                host.clone(),
                conn,
                a.clone(),
                tx.clone(),
                directory.clone(),
                fresh,
                Method::Device,
            ) {
                Ok(()) => return,
                Err(e) => got.push(os_text(&e, None)),
            }
        }
        let profile = a.id.as_deref().unwrap_or_default();
        let failed_as = |why: String| Said {
            login: Some(wire::ChatLogin { reason: Some(Some(why.clone())), ..login(LoginState::Failed) }),
            ..failed(why)
        };
        if ok && fresh {
            if let Err(e) = store::add("codex", a.name.as_deref(), &directory, None, None) {
                let _ = fs::remove_dir_all(&directory);
                return finish(&host, &tx, &a, failed_as(said(&e)));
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
            return finish(&host, &tx, &a, failed_as(why));
        }
        let who = codex_who(Path::new(&directory));
        let login = wire::ChatLogin { who: Some(who.clone()), ..login(LoginState::SignedIn) };
        finish(&host, &tx, &a, Said { signed_in: Some(true), who: Some(who), login: Some(login), ..Default::default() });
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
fn codex_who(directory: &Path) -> Option<String> {
    use base64::Engine as _;
    #[derive(Deserialize)]
    struct Claims {
        email: Option<String>,
    }
    let token = codex_auth(directory)?.tokens?.id_token?;
    let body = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<Claims>(&bytes).ok()?.email.filter(|e| !e.is_empty())
}

/// The address a browser ended on, sent on to the browser sign-in this connection runs (codex's own server here).
fn callback(server: &Server, conn: u64, a: &wire::Accounts, tx: Sender) {
    let say = |said: Said| sent(a, Said { cb: a.cb.clone(), ..said });
    let running = server
        .setup
        .running
        .get(&("accounts", conn))
        .filter(|r| r.live());
    let port = running.and_then(|r| r.port);
    let Some(port) = port else {
        send_on(&tx, say(failed(wording::say("subscriptions.no_sign_in", &[]))));
        return;
    };
    let given = url::Url::parse(a.url.as_deref().unwrap_or_default().trim()).ok();
    let Some(query) = given
        .filter(|s| s.path().ends_with("/auth/callback"))
        .and_then(|s| s.query().filter(|q| !q.is_empty()).map(str::to_owned))
    else {
        send_on(&tx, say(failed(wording::say("subscriptions.not_callback", &[]))));
        return;
    };
    let a = a.clone();
    std::thread::spawn(move || {
        let say = |said: Said| sent(&a, Said { cb: a.cb.clone(), ..said });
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
                    send_on(&tx, say(failed(e.to_string())));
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
            let page = wire::CallbackPage {
                status: i64::from(status).into(),
                r#type: Some(kind),
                body: String::from_utf8_lossy(&body).into_owned(),
                location,
            };
            send_on(&tx, say(Said { page: Some(page), ..Default::default() }));
            return;
        }
        send_on(&tx, say(failed(wording::say("host_status.no_answer", &[]))));
    });
}

// ---- a chat on a subscription

/// The id of the account a chat's on ("": the CLI's own sign-in, or a model on no subscription): its agent's, or the one
/// picked for it since that was started.
pub(crate) fn profile(meta: &crate::meta::SessionMeta) -> String {
    let program = crate::sessions::program(meta.model.as_deref());
    if !store::PROVIDERS.contains(&program) {
        return String::new();
    }
    meta.profiles_next.get(program).or_else(|| meta.profiles.get(program)).cloned().unwrap_or_default()
}

/// A chat's subscription's usage key, or None for a model on none.
pub(crate) fn subscription(meta: &crate::meta::SessionMeta) -> Option<String> {
    let program = crate::sessions::program(meta.model.as_deref());
    store::PROVIDERS
        .contains(&program)
        .then(|| store::usage_key(program, &profile(meta)))
}

/// The usage key of the subscription a chat's agent runs on: what it says of its limits is that one's, whatever's been
/// picked for the chat since.
pub(crate) fn agent_subscription(server: &Server, session: &crate::state::Session) -> Option<String> {
    let on = subscription(&session.meta)?;
    Some(server.setup.chat_logins.get(session.session_id()).and_then(|c| c.runs_on.clone()).unwrap_or(on))
}

/// What a session's listing says of its account: (account, account_gone, account_disabled).
pub(crate) fn listed(meta: &crate::meta::SessionMeta) -> (Option<store::Account>, bool, bool) {
    let profile = profile(meta);
    let account = store::account(&profile);
    let child_draft = meta.draft && meta.spawned_by.is_some();
    let disabled = !child_draft && subscription(meta).is_some_and(|k| store::disabled(&k));
    let gone = !profile.is_empty() && account.is_none();
    (account, gone, disabled)
}

/// A provider's account a new chat takes, picked: kept, and the new chats not written in yet take it.
pub(crate) fn account_kept(server: &mut Server, program: &str, profile: &str) {
    if store::select(program, profile).is_err() {
        return;
    }
    if program == "claude" {
        crate::claude_models::selected(server, profile);
        server.setup.claude_lookup.notify_one();
    }
    let dir = server.dir.clone();
    let mut moved = vec![];
    for s in server.sessions.values_mut() {
        if s.meta.draft
            && s.process.is_none()
            && !s.meta.fork_from.as_deref().is_some_and(|s| !s.is_empty())
            && !s.meta.spawned_by.as_deref().is_some_and(|s| !s.is_empty())
            && !s.meta.account_picked
        {
            s.meta.profiles.insert(program.to_string(), profile.to_string());
            let _ = s.save(&dir);
            moved.push(s.session_id().to_owned());
        }
    }
    for sid in moved {
        tell_login(server, &sid);
    }
    server.dirty = true;
}

/// A subscription disabled: every chat on it stopped, and listed so.
pub(crate) fn subscription_disabled(server: &mut Server, key: &str) {
    crate::hostresume::forget();
    let dir = server.dir.clone();
    let mut stopped = Vec::new();
    for (sid, s) in &mut server.sessions {
        let on = subscription(&s.meta);
        // (not resumed onto it: disabled by hand)
        if on.as_deref() == Some(key)
            && !crate::hostresume::wanted(&s.meta)
            && s.meta.resume_at.take().is_some()
        {
            let _ = s.save(&dir);
        }
        // (its agent's own, not one picked for the chat since)
        let runs_on = server.setup.chat_logins.get(sid).and_then(|c| c.runs_on.clone()).or(on);
        if runs_on.as_deref() == Some(key)
            && let Some(proc) = s.process.as_mut().filter(|p| !p.stopping)
        {
            proc.stop(false, false);
            eprintln!(
                "baude-server: {}: its subscription's disabled: its agent stopped",
                s.session_id()
            );
            if s.meta.spawned_by.is_some() {
                stopped.push((s.session_id().to_owned(), s.title(), s.meta.spawned_by.clone()));
            }
        }
    }
    for (sid, title, parent) in stopped {
        tell_parent(server, &sid, title, parent.as_deref(), ChildStopped::Disabled);
    }
    server.dirty = true;
}

/// A chat moved onto another of its host's accounts for its model's provider: now, or, while a turn's going, as its agent
/// is next started (settle), which is before its next message.
fn use_account(host: &Host, sid: &str, profile: &str) -> Result<(), StoreError> {
    let (program, was, transcript, thread) = {
        let mut server = host.lock().unwrap();
        let dir = server.dir.clone();
        let s = server.sessions.get_mut(sid);
        let program = s.as_ref().map(|s| crate::sessions::program(s.meta.model.as_deref()));
        let Some(program) = program.filter(|p| store::PROVIDERS.contains(p)) else {
            return Err(StoreError::Say("subscriptions.no_account_here"));
        };
        let s = s.unwrap();
        if !profile.is_empty() && store::account(profile).is_none_or(|a| a.provider != program) {
            return Err(StoreError::Say("subscriptions.gone"));
        }
        let was = s.meta.profiles.get(program).cloned().unwrap_or_default();
        if profile == was {
            if s.meta.profiles_next.remove(program).is_some() {
                let _ = s.save(&dir);
            }
            tell_login(&mut server, sid);
            account_kept(&mut server, program, profile);
            return Ok(());
        }
        if program == "antigravity" && s.begun(&dir) {
            return Err(StoreError::Say("subscriptions.antigravity_switch_existing"));
        }
        if s.busy || crate::sessions::owes_turn(s) {
            picked_at_turn(&mut server, sid, program, profile);
            return Ok(());
        }
        (program, was, own_transcript(&dir, &s.meta, program), s.meta.cli_id.as_deref().map(str::to_owned))
    };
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
    let Some(s) = server.sessions.get_mut(sid) else {
        return Ok(());
    };
    if s.busy {
        // (a turn begun as it was carried: what that writes is carried once it's over)
        picked_at_turn(&mut server, sid, program, profile);
        return Ok(());
    }
    moved_to(s, program, profile, path);
    if let Some(proc) = s.process.as_mut().filter(|p| !p.stopping) {
        proc.stop(false, false);
    }
    let _ = s.save(&dir);
    tell_login(&mut server, sid);
    account_kept(&mut server, program, profile);
    Ok(())
}

/// An account picked for a chat whose turn's going: kept with it, so a restart doesn't lose it.
fn picked_at_turn(server: &mut Server, sid: &str, program: &str, profile: &str) {
    let dir = server.dir.clone();
    if let Some(s) = server.sessions.get_mut(sid) {
        s.meta.profiles_next.insert(program.to_owned(), profile.to_owned());
        let _ = s.save(&dir);
    }
    tell_login(server, sid);
    account_kept(server, program, profile);
}

/// The transcript claude itself keeps for a chat, which goes with it to another account.
fn own_transcript(dir: &Path, chat: &crate::meta::SessionMeta, program: &str) -> Option<PathBuf> {
    let finder = Some(TranscriptFinder::of(chat, dir)).filter(|f| program == "claude" && matches!(f, TranscriptFinder::Agent { .. }));
    finder.and_then(TranscriptFinder::find)
}

/// A chat on another account from now, its record carried there (path: claude's transcript, if it was).
fn moved_to(s: &mut crate::state::Session, program: &str, profile: &str, path: Option<String>) {
    s.meta.profiles.insert(program.to_owned(), profile.to_owned());
    if program == "antigravity" {
        s.meta.cli_id = Default::default();
    }
    s.meta.account_picked = true;
    s.meta.profiles_next.remove(program);
    if program == "claude" {
        let _ = store::use_claude_session(s.session_id(), profile);
        if let Some(path) = path {
            s.meta.path = Some(path);
        }
    }
}

/// Whether an account picked for a chat while a turn was going is still to be carried out.
pub(crate) fn unsettled(meta: &crate::meta::SessionMeta) -> bool {
    meta.profiles_next.contains_key(crate::sessions::program(meta.model.as_deref()))
}

/// An account picked for a chat while a turn was going carried out, as its agent's about to be started. One that can't be
/// is still picked, and says why: nothing's sent on the account the chat was moved off.
pub(crate) fn settle(server: &mut Server, session: &mut crate::state::Session) -> Result<(), String> {
    let program = crate::sessions::program(session.meta.model.as_deref());
    let Some(next) = session.meta.profiles_next.get(program).cloned() else { return Ok(()) };
    let was = session.meta.profiles.get(program).cloned().unwrap_or_default();
    let dir = server.dir.clone();
    let transcript = own_transcript(&dir, &session.meta, program);
    let path = carry_chat(program, session.meta.cli_id.as_deref(), transcript.as_deref(), &was, &next).inspect_err(|e| {
        eprintln!("baude-server: {}: not moved to another account: {e}", session.session_id());
    })?;
    moved_to(session, program, &next, path);
    let _ = session.save(&dir);
    tell(server, session);
    Ok(())
}

/// What chats about to leave an account (another picked for them, their turn not over) have there carried to the other
/// now, as the account's folder goes with it.
fn carry_leaving(host: &Host, profile: &str) {
    let Some(program) = store::account(profile).map(|a| a.provider) else { return };
    let picked = |chat: &std::sync::Arc<crate::meta::SessionMeta>| {
        let next = chat.profiles_next.get(&program).filter(|_| chat.profiles.get(&program).is_some_and(|p| p == profile))?;
        Some((chat.cli_id.clone(), own_transcript(&host.fixed.dir, chat, &program), next.clone()))
    };
    for (thread, transcript, next) in host.fixed.chats.all().iter().filter_map(picked) {
        if let Err(e) = carry_chat(&program, thread.as_deref(), transcript.as_deref(), profile, &next) {
            eprintln!("baude-server: a chat's record not carried off an account being removed: {e}");
        }
    }
}

/// A chat's own record carried from the account it ran under to the one it goes on under:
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
    let projects = if !now.is_empty() && store::account(now).is_some_and(|a| a.kind == "folder")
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

/// What a chat's claude said, as its account hears it: the session it's in remembered on its
/// account, a usage limit that refused its turn kept (till when), its rate_limit_events kept as its subscription's
/// usage (usage_seen.json) and the subscription auto-disabled where that says it's exhausted; and its sign-in
/// moved (heard).
/// What a chat's agent said that's the host's own: its account's limits and sign-in (claude's), and an adapter's
/// notes for the host (Codex's: its thread's id, when a limit resets, its subscription used up). Whether it's
/// taken here (true: not a head's).
pub(crate) fn claude_message(
    server: &mut Server,
    session: &mut crate::state::Session,
    said: &AgentSaid,
    msg: &Value,
) -> bool {
    let sid = session.session_id().to_owned();
    crate::hostkept::heard(server, session, said, msg);
    match (said.kind.as_deref(), said.subtype.as_deref()) {
        (Some("_stopping"), _) => {
            // (an adapter's agent that can't go on, stopping itself: as one the host stopped)
            if let Some(proc) = session.process.as_mut() {
                proc.stopping = true;
            }
            return true;
        }
        (Some("_limit_reset"), _) => {
            if let Some(reset) = said.reset
                && server.setup.limit_resets.insert(sid.clone(), reset) != Some(reset)
            {
                let parent = session.meta.spawned_by.clone();
                tell_parent(server, &sid, session.title(), parent.as_deref(), ChildStopped::Limit(Some(reset)));
            }
            return true;
        }
        (Some("_codex_exhausted"), _) => {
            let key = store::usage_key("codex", said.profile.as_deref().unwrap_or_default());
            let reset = said.reset;
            if store::exhausted(&key, reset.map(crate::hostresume::after)) {
                limit_reached(server, session, &key, reset);
            }
            return true;
        }
        (Some("_agy_models"), _) => {
            // (a chat's agy said its account's models: antigravity.rs's catalog)
            if crate::antigravity::model_update(said.choices.clone(), said.profile.as_deref().unwrap_or_default()) {
                server.info_dirty = true;
            }
            return true;
        }
        (Some("_agy_exhausted"), _) => {
            // (agy said its quota's used up: the subscription disabled only where its limits say every other model
            // family's used up too, so chats on another family go on)
            let profile = said.profile.as_deref().unwrap_or_default();
            let key = store::usage_key("antigravity", profile);
            let reset = said.reset;
            let read = last_usage().remove(&key).map(|r| r.1);
            if all_families_exhausted(read.as_deref(), said.model.as_deref())
                && store::exhausted(&key, reset.map(crate::hostresume::after))
            {
                limit_reached(server, session, &key, reset);
            }
            return true;
        }
        (Some("system"), Some("codex_discard_empty_thread")) => {
            session.meta.cli_id = Default::default();
            let _ = session.save(&server.dir);
            return true;
        }
        (Some("system"), Some("codex_turn_started")) => {
            let thread = said.session_id.clone();
            if !session.meta.ephemeral && session.meta.cli_id != thread {
                session.meta.cli_id = thread;
                session.meta.codex_started = true;
                let _ = session.save(&server.dir);
            }
            return false;
        }
        (Some("system"), Some("codex_context")) => {
            crate::sessions::keep_context(server, session, said.usage.as_ref().unwrap_or(&Value::Null));
            return false;
        }
        _ => {}
    }
    if crate::sessions::program(session.meta.model.as_deref()) != "claude" {
        return false;
    }
    // (the agent's own, not one picked since it was started)
    let profile = session.meta.profiles.get("claude").cloned().unwrap_or_default();
    if said.is("system")
        && said.subtype_is("init")
        && let Some(cli) = said.session_id.as_deref().filter(|c| !c.is_empty())
        && !profile.is_empty()
        && server.setup.remembered.insert(sid.clone())
    {
        let _ = store::remember_claude_session(cli, &profile);
    }
    if let Some(reset) = claude_limit(said)
        && server.setup.limit_resets.insert(sid.clone(), reset) != Some(reset)
    {
        let parent = session.meta.spawned_by.clone();
        tell_parent(server, &sid, session.title(), parent.as_deref(), ChildStopped::Limit(Some(reset)));
    }
    if said.is("rate_limit_event") {
        let key = agent_subscription(server, session).unwrap_or_else(|| store::usage_key("claude", &profile));
        let reset = server.setup.limit_resets.get(&sid).copied();
        let until = reset.map(crate::hostresume::after);
        if said.rate_limit_info.as_ref().is_some_and(|info| note_limits(&server.dir, &key, info))
            && store::exhausted(&key, until)
        {
            limit_reached(server, session, &key, reset);
        }
    }
    heard(server, session, said);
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
    if agent_subscription(server, session).as_deref() == Some(key)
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

/// Why a chat another started stopped: a usage limit refused its turn (till when, if it's said), or its subscription
/// was disabled.
pub(crate) enum ChildStopped {
    Limit(Option<f64>),
    Disabled,
}

/// at as an agent's told it: its time here, with its date unless that's today.
pub(crate) fn local_time(at: f64) -> String {
    let z = crate::platform::local_zoned(at as i64);
    let time = format!("{:02}:{:02}", z.hour(), z.minute());
    if crate::platform::local_zoned(crate::state::now() as i64).date() == z.date() {
        time
    } else {
        format!("{} {time}", z.date())
    }
}

/// A chat another started (spawned_by, on this host) stopped as its subscription can't carry it on: the chat that
/// started it told, as a message from it between its turns, which chat and why (BaudeInternal#658). One kept at a
/// time per chat.
pub(crate) fn tell_parent(server: &mut Server, sid: &str, title: Option<String>, parent: Option<&str>, why: ChildStopped) {
    let Some(parent) = parent.filter(|p| *p != sid && server.sessions.contains_key(*p)) else {
        return;
    };
    let title = title.unwrap_or_else(|| wording::say("common.untitled", &[]));
    let chat = || ("chat", title.as_str().into());
    let text = match why {
        ChildStopped::Limit(Some(at)) => {
            wording::say("child_stopped.limit_until", &[chat(), ("time", local_time(at).into())])
        }
        ChildStopped::Limit(None) => wording::say("child_stopped.limit", &[chat()]),
        ChildStopped::Disabled => wording::say("child_stopped.disabled", &[chat()]),
    };
    let sender = wire::StoredSender {
        kind: wire::StoredSenderKind::Chat,
        name: Some(title.clone()),
        host: Some(server.id().to_owned()),
        host_name: Some(server.name().to_owned()),
        session: Some(sid.to_owned()),
        ..Default::default()
    };
    crate::reports::add(server, parent, &text, sender, Some(format!("child-stopped:{sid}")));
}

/// When the limit a Claude Code message says refused its request resets, or None.
fn claude_limit(said: &AgentSaid) -> Option<f64> {
    let info = if said.is("rate_limit_event") {
        said.rate_limit_info.as_ref()
    } else if said.is("assistant") && said.error.as_deref() == Some("rate_limit") {
        said.api_error_params.rate_limit_info.as_ref().filter(|p| p.status.is_some()).or(said.rate_limit_info.as_ref())
    } else {
        return None;
    };
    info.filter(|i| i.status.as_deref() == Some("rejected"))?.resets_at
}

/// A chat's claude started under its Claude account (with the profile the chat's meta
/// keeps; "": the CLI's own sign-in, nothing changed). A folder account's folder is its CLAUDE_CONFIG_DIR; a token
/// account's token goes on a pipe whose reading end only the child gets, nothing in its environment that would sign it
/// in otherwise. The reading end returned is the caller's to drop once the child's started.
pub(crate) fn claude_account(
    meta: &crate::meta::SessionMeta,
    command: &mut tokio::process::Command,
) -> std::io::Result<Option<crate::platform::TokenGuard>> {
    claude_profile(meta.profiles.get("claude").map_or("", String::as_str), command)
}

/// Use the same credentials for model discovery as for an actual chat.
pub(crate) fn claude_profile(
    profile: &str,
    command: &mut tokio::process::Command,
) -> std::io::Result<Option<crate::platform::TokenGuard>> {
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

/// agy's own sign-in for an Antigravity account: `agy acp --login` in a new
/// account's isolated folder (or the account's own: id), never the CLI's own keychain sign-in. What it says is told as
/// it comes (line); once it's done and a disposable session there says it's signed in, the account's kept.
pub(crate) fn antigravity_sign_in(
    host: &Host,
    conn: u64,
    a: &wire::Accounts,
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
        finish(host, tx, a, failed("this connection runs a sign-in already"));
        return Ok(());
    }
    let profile = a.id.clone().unwrap_or_default();
    let fresh = profile.is_empty();
    let name = if fresh {
        store::check_name("antigravity", a.name.as_deref())?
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
    let (host, a, tx) = (host.clone(), a.clone(), tx.clone());
    std::thread::spawn(move || {
        let mut got = vec![];
        lines(out, |line| {
            let line = ESCAPES.replace_all(&line, "").trim().to_owned();
            if !line.is_empty() {
                got.push(line.clone());
                send_on(&tx, sent(&a, Said { line: Some(line), ..Default::default() }));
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
                    return finish(&host, &tx, &a, failed(said(&e)));
                }
            }
        } else if !ok && fresh {
            let _ = fs::remove_dir_all(&directory);
        } else if ok {
            forget_usage(&profile);
            let dir = host.fixed.dir.clone();
            forget_seen_limits(&dir, &profile);
        }
        if !ok {
            let why = got
                .iter()
                .rev()
                .find(|l| l.to_lowercase().starts_with("error"))
                .cloned()
                .unwrap_or_else(|| wording::say("subscriptions.antigravity_failed", &[]));
            return finish(&host, &tx, &a, failed(why));
        }
        crate::providers::antigravity_signed_in(&host, &who);
        let shown = if name.is_empty() { store::account(&who).map(|a| a.name) } else { Some(name) };
        finish(&host, &tx, &a, Said { signed_in: Some(true), who: Some(shown), ..Default::default() });
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_limit_event_reads_its_windows() {
        let info: RateLimits = crate::given::parse(
            br#"{"rateLimitType":"five_hour","status":"allowed","utilization":0.25,"resetsAt":1800000000,
                "unifiedWindows":{"seven_day":{"utilization":0.5,"resets_at":"2027-01-15T10:00:00Z"},
                                  "odd":{"utilization":"x"},"opus":{"utilization":1,"resetsAt":1800000000000}}}"#,
        )
        .unwrap();
        let mut got = info.unified_windows.clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], ("opus".to_owned(), 1.0, Some(1_800_000_000.0)));
        assert_eq!(got[1].0, "seven_day");
        assert!(got[1].2.is_some());
        assert_eq!(got[1].2, store::reset_time(&serde_json::json!("2027-01-15T10:00:00Z")));
        assert_eq!(info.utilization, Some(0.25));
        assert_eq!(info.resets_at, Some(1_800_000_000.0));
    }
}
