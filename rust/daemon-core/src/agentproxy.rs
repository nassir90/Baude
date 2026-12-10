//! An agent run here for a caller on another host of the mesh, as baudelib/agentproxy.py's Run does it: a model the
//! caller can't reach as an API (Apple's, MLX's), run by its program (apple-claude, pi-claude) in an empty folder of
//! its own, with no tools of its own: its MCP servers are relays (mcp-relay) that connect to this host and are
//! carried to the caller. What it says goes back as out/err lines, then exit.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use base64::Engine;
use baude_wire::{Outgoing, types as wire};
use serde_json::{Value, json};

use crate::{
    models,
    server::{Host, Sender, Server},
};

/// Every relay's number, none the same as another's, whichever connection it's on.
static RELAY_NUMBERS: AtomicU64 = AtomicU64::new(1);

/// A program run here for a caller elsewhere.
pub(crate) struct Run {
    model: String,
    chat: Option<String>,
    /// The caller's member id (its connection's origin), if it came through the mesh.
    member: Option<String>,
    conn: u64,
    tx: Sender,
    token: String,
    pid: i32,
    /// Lines for its program's stdin, written by a thread of the run's own (as Python writes from the run's thread), so
    /// a program that isn't reading never holds the server. Dropped: its stdin closed once what's queued is written.
    stdin: Option<mpsc::Sender<String>>,
    folder: PathBuf,
    /// Its MCP servers' relays: number -> the relay's connection.
    relays: BTreeMap<u64, u64>,
}

/// The agent runs here, and what's whose.
#[derive(Default)]
pub(crate) struct Runs {
    runs: BTreeMap<String, Run>,
    /// A caller's connection -> its run.
    by_conn: BTreeMap<u64, String>,
    /// A relay's connection -> (its run, its number).
    relays: BTreeMap<u64, (String, u64)>,
}

/// (member, its value there) of an agent's model, None for any other.
pub(crate) fn split(model: Option<&str>) -> Option<(String, String)> {
    let rest = model?.strip_prefix(models::AGENT)?;
    let (member, inner) = rest.split_once('/').unwrap_or((rest, ""));
    (crate::state::is_id(member) && !inner.is_empty())
        .then(|| (member.to_owned(), inner.to_owned()))
}

/// Can this machine run a model of Apple's or pi's (server.py's can_run, for what's run as an agent).
pub(crate) fn can_run_here(model: &str) -> bool {
    if models::SERVED.iter().any(|p| model.starts_with(p)) {
        return models::pi_installed();
    }
    crate::providers::runnable()
        .iter()
        .any(|m| m.value == model)
}

fn exe(program: &str) -> Option<PathBuf> {
    match program {
        "apple" => models::apple_exe(),
        _ => Some(models::pi_exe()),
    }
}

fn hex_token(n: usize) -> String {
    let mut b = vec![0; n];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b);
    hex::encode(b)
}

/// Is rel a path under one of a session's entries (its name with one of ids in it), going nowhere else?
fn within(rel: &str, ids: &[String]) -> bool {
    let rel2 = rel.replace('\\', "/");
    let parts: Vec<&str> = rel2.split('/').collect();
    !rel.starts_with('/')
        && parts.iter().all(|p| !matches!(*p, "" | "." | ".."))
        && ids.iter().any(|i| parts[0].contains(i.as_str()))
}

/// A pi session file's bytes, said to be cwd's.
fn retarget(data: &[u8], cwd: &str) -> Vec<u8> {
    let (first, rest) = match data.iter().position(|b| *b == b'\n') {
        Some(i) => (&data[..i], &data[i..]),
        None => (data, &b""[..]),
    };
    let Ok(mut head) = serde_json::from_slice::<Value>(first) else {
        return data.to_vec();
    };
    if !head.is_object() || head["type"] != "session" || cwd.is_empty() {
        return data.to_vec();
    }
    head["cwd"] = json!(cwd);
    let mut out = serde_json::to_vec(&head).unwrap_or_default();
    out.extend_from_slice(rest);
    out
}

/// files (pack's) written under root, those of a session's (ids) only, each said to be cwd's. False if one wasn't.
fn unpack<'a>(root: &Path, files: impl Iterator<Item = (&'a str, &'a str)>, ids: &[String], cwd: &str) -> bool {
    let mut ok = true;
    for (rel, data) in files {
        if !within(rel, ids) {
            continue;
        }
        let path = root.join(rel);
        let wrote = (|| -> Result<(), ()> {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|_| ())?;
            std::fs::create_dir_all(path.parent().ok_or(())?).map_err(|_| ())?;
            let part = PathBuf::from(format!("{}.part", path.display()));
            std::fs::write(&part, retarget(&bytes, cwd)).map_err(|_| ())?;
            std::fs::rename(&part, &path).map_err(|_| ())
        })();
        ok &= wrote.is_ok();
    }
    ok
}

/// agent: a model of this machine's run here for the caller on conn. Its run's id, or the error said.
pub(crate) fn start(
    host: &Host,
    server: &mut Server,
    conn: u64,
    socket: &Path,
    asked: &wire::Agent,
) -> Outgoing {
    let error = |said: String| -> Outgoing { crate::server::failed(asked.req.clone(), said).into() };
    if server.setup.agents.by_conn.contains_key(&conn) {
        return error("this connection runs an agent already".into());
    }
    let model = asked.model.clone().unwrap_or_else(|| "None".into());
    let program = models::model_program(asked.model.as_deref());
    if split(asked.model.as_deref()).is_some() || program == "claude" {
        return error(format!("not a model run as an agent here: {model}"));
    }
    if asked.model.is_none() || !can_run_here(&model) {
        let said = crate::wording::say_with(
            "host_errors.cant_run",
            &[("host", server.name().into()), ("model", model.as_str().into())],
        );
        return error(said);
    }
    let Some(exe) = exe(program) else {
        return error(format!("agent executable not found: {program}"));
    };
    let given = |s: &Option<Option<String>>| s.clone().flatten().filter(|e| !e.is_empty());
    let effort = (program == "pi").then(|| given(&asked.effort)).flatten();
    let resume = given(&asked.resume).filter(|r| crate::state::is_id(r));
    let names: Vec<String> =
        asked.servers.iter().flatten().filter(|n| crate::state::is_id(n)).take(16).cloned().collect();
    let (id, token) = (hex_token(8), hex_token(16));
    let folder = match tempfile_dir() {
        Ok(f) => f,
        Err(e) => return error(crate::state::os_text(&e, None)),
    };
    let ids: Vec<String> = match &resume {
        Some(r) if asked.persist != Some(false) && program == "pi" => vec![r.clone()],
        _ => vec![],
    };
    let sessions = folder.join("sessions");
    let told = asked.cwd.clone().unwrap_or_default();
    let real = std::fs::canonicalize(&folder).unwrap_or_else(|_| folder.clone());
    // (pi's session files, path -> base64: any JSON in the schema, each a string)
    let files = asked.sessions.iter().flatten().filter_map(|(rel, data)| Some((rel.as_str(), data.as_str()?)));
    if !ids.is_empty() && !unpack(&sessions, files, &ids, &real.to_string_lossy()) {
        let _ = std::fs::remove_dir_all(&folder);
        return error(crate::wording::say("agent_proxy.pi_not_written", &[]));
    }
    // (this binary's own mcp-relay: no Python)
    let me = crate::state::own_exe();
    let servers: serde_json::Map<String, Value> = names
        .iter()
        .map(|n| {
            (
                n.clone(),
                json!({"command": me,
        "args": ["mcp-relay", "--socket", socket, id, n, token]}),
            )
        })
        .collect();
    let cfg = json!({"mcpServers": servers});
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        "manual",
        "--model",
    ]
    .map(str::to_owned)
    .to_vec();
    args.push(model.clone());
    if let Some(r) = &resume {
        args.extend(["--resume".into(), r.clone()]);
    }
    if let Some(e) = &effort {
        args.extend(["--effort".into(), e.clone()]);
    }
    args.extend([
        "--tools".into(),
        String::new(),
        "--mcp-config".into(),
        crate::text::json_str(&cfg),
    ]);
    if let Some(s) = asked.system_prompt.clone().flatten() {
        args.extend(["--system-prompt".into(), s.to_owned()]);
    }
    if let Some(s) = asked.append_system_prompt.clone().flatten().filter(|_| program == "pi") {
        args.extend(["--append-system-prompt".into(), s.to_owned()]);
    }
    if asked.persist == Some(false) {
        args.push("--no-session-persistence".into());
    }
    let mut cmd = Command::new(&exe);
    cmd.args(&args)
        .current_dir(&folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .envs(crate::accounts::claude_env())
        .env(
            "BAUDE_TOOLS_CWD",
            told.chars().take(4096).collect::<String>(),
        );
    if !ids.is_empty() {
        cmd.env("BAUDE_PI_SESSIONS", &sessions)
            .env("BAUDE_PI_RELAY", "1");
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&folder);
            return error(crate::state::os_text(&e, Some(&exe)));
        }
    };
    let tx = server.connections[&conn].tx.clone();
    let stdin = child.stdin.take().map(writer);
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let pid = child.id() as i32;
    {
        let tx = tx.clone();
        std::thread::spawn(move || read(err, "err", &tx));
    }
    {
        let (tx, host, id) = (tx.clone(), Arc::downgrade(host), id.clone());
        std::thread::spawn(move || {
            read(out, "out", &tx);
            let status = child.wait();
            let code = status
                .ok()
                .and_then(crate::platform::exit_code)
                .unwrap_or(-1);
            let _ = tx.send(json!({"op": "exit", "code": code}));
            if let Some(host) = host.upgrade() {
                end(&mut host.lock().unwrap(), &id);
            }
        });
    }
    let member = server.connections[&conn]
        .origin
        .as_ref()
        .map(|o| o.member.clone());
    let runs = &mut server.setup.agents;
    runs.by_conn.insert(conn, id.clone());
    runs.runs.insert(
        id.clone(),
        Run {
            model,
            chat: resume,
            member,
            conn,
            tx,
            token,
            pid,
            stdin,
            folder,
            relays: BTreeMap::new(),
        },
    );
    wire::AgentStarted { req: asked.req.clone(), run: Some(id), ..Default::default() }.into()
}

fn tempfile_dir() -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    for _ in 0..100 {
        let p = base.join(format!("baude-agent-{}", hex_token(4)));
        match std::fs::create_dir(&p) {
            Ok(()) => {
                crate::platform::set_mode(&p, 0o700)?;
                return Ok(p);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

/// A program's stdin written from a thread of its own: the lines sent, in order, until the sender's dropped or a write fails.
fn writer(mut pipe: ChildStdin) -> mpsc::Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in rx {
            if pipe
                .write_all(line.as_bytes())
                .and_then(|()| pipe.flush())
                .is_err()
            {
                break;
            }
        }
    });
    tx
}

fn read(stream: impl std::io::Read, op: &str, tx: &Sender) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
        let line = String::from_utf8_lossy(&buf).into_owned();
        if !str::trim(&line).is_empty() {
            let _ = tx.send(json!({"op": op, "line": line.strip_suffix('\n').unwrap_or(&line)}));
        }
        buf.clear();
    }
}

/// Whether conn runs an agent here (in, close, kill, mcp and mcp_close are then its run's).
pub(crate) fn runs_on(server: &Server, conn: u64) -> bool {
    server.setup.agents.by_conn.contains_key(&conn)
}

/// A message from the caller, for its run.
pub(crate) fn take(server: &mut Server, conn: u64, msg: &Value) {
    let Some(id) = server.setup.agents.by_conn.get(&conn).cloned() else {
        return;
    };
    let op = msg["op"].as_str().unwrap_or("");
    match op {
        "in" => {
            if let (Some(line), Some(run)) =
                (msg["line"].as_str(), server.setup.agents.runs.get(&id))
                && let Some(stdin) = &run.stdin
            {
                let _ = stdin.send(format!("{line}\n"));
            }
        }
        "close" => {
            if let Some(run) = server.setup.agents.runs.get_mut(&id) {
                run.stdin = None;
            }
        }
        "kill" => end(server, &id),
        "mcp" => {
            let relay = server
                .setup
                .agents
                .runs
                .get(&id)
                .and_then(|r| msg["conn"].as_u64().and_then(|n| r.relays.get(&n)).copied());
            if let (Some(relay), Some(line)) = (relay, msg["line"].as_str()) {
                server.send_raw(relay, crate::state::encode(wire::McpLine { line: Some(line.to_owned()), ..Default::default() }));
            }
        }
        "mcp_close" => {
            let relay = server
                .setup
                .agents
                .runs
                .get_mut(&id)
                .and_then(|r| msg["conn"].as_u64().and_then(|n| r.relays.remove(&n)));
            if let Some(relay) = relay {
                server.setup.agents.relays.remove(&relay);
                close_relay(server, relay);
            }
        }
        _ => {}
    }
}

/// A relay's connection closed (its sender dropped, so its channel ends): its process sees its socket close.
fn close_relay(server: &mut Server, relay: u64) {
    server.connections.remove(&relay);
}

/// mcp_relay: a relay of a run's program connected, for its server name: Some(its number) if it's the run's.
pub(crate) fn relay(server: &mut Server, conn: u64, asked: &wire::McpRelay) -> Option<u64> {
    let id = asked.run.clone()?;
    let run = server.setup.agents.runs.get_mut(&id)?;
    let name = asked.name.as_deref().filter(|n| crate::state::is_id(n));
    if asked.token.as_deref() != Some(run.token.as_str()) || name.is_none() {
        return None;
    }
    let n = RELAY_NUMBERS.fetch_add(1, Ordering::Relaxed);
    run.relays.insert(n, conn);
    let _ = run
        .tx
        .send(json!({"op": "mcp_open", "conn": n, "name": name}));
    server.setup.agents.relays.insert(conn, (id, n));
    Some(n)
}

/// mcp_line from a relay's connection: carried to its run's caller. None if conn isn't a relay.
pub(crate) fn relay_line(server: &Server, conn: u64, asked: &wire::McpLine) -> Option<()> {
    let (id, n) = server.setup.agents.relays.get(&conn)?;
    if let (Some(run), Some(line)) = (server.setup.agents.runs.get(id), asked.line.as_deref())
        && run.relays.contains_key(n)
    {
        let _ = run.tx.send(json!({"op": "mcp", "conn": n, "line": line}));
    }
    Some(())
}

/// A connection gone: its run ended (its caller's), or its relay said gone.
pub(crate) fn connection_gone(server: &mut Server, conn: u64) {
    if let Some(id) = server.setup.agents.by_conn.get(&conn).cloned() {
        end(server, &id);
    }
    if let Some((id, n)) = server.setup.agents.relays.remove(&conn)
        && let Some(run) = server.setup.agents.runs.get_mut(&id)
        && run.relays.remove(&n).is_some()
    {
        let _ = run.tx.send(json!({"op": "mcp_close", "conn": n}));
    }
}

/// A run stopped, and its folder and relays let go of.
pub(crate) fn end(server: &mut Server, id: &str) {
    let Some(mut run) = server.setup.agents.runs.remove(id) else {
        return;
    };
    server.setup.agents.by_conn.retain(|_, r| r != id);
    run.stdin = None;
    crate::platform::terminate_pid(run.pid as u32);
    let pid = run.pid as u32;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        // (still there: killed; reaped by its reader)
        if crate::platform::pid_alive(pid) {
            crate::platform::kill_pid(pid);
        }
    });
    for relay in run.relays.values() {
        server.setup.agents.relays.remove(relay);
        close_relay(server, *relay);
    }
    let _ = std::fs::remove_dir_all(&run.folder);
    let _ = run.conn;
}

/// Every run here stopped (the host quitting).
pub(crate) fn end_all(server: &mut Server) {
    let ids: Vec<String> = server.setup.agents.runs.keys().cloned().collect();
    for id in ids {
        end(server, &id);
    }
}

/// What a restart waits for of these: each agent run here for a chat on another host (RestartBlocker).
pub(crate) fn blockers(server: &Server) -> Vec<wire::RestartBlocker> {
    server
        .setup
        .agents
        .runs
        .values()
        .map(|run| {
            let host = run.member.as_deref().map_or("?".to_owned(), |m| {
                server.mesh.name(server.id(), server.name(), m)
            });
            wire::RestartBlocker {
                kind: wire::RestartBlockerKind::Agent,
                name: run.model.clone(),
                session: run.chat.clone(),
                host: run.member.clone(),
                what: Some(crate::wording::say_with(
                    "hosts.restart_agent",
                    &[("model", (&run.model).into()), ("host", host.into())],
                )),
                ..Default::default()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_sessions() {
        let ids = vec!["abc".to_owned()];
        assert!(within("2026_abc.jsonl", &ids));
        assert!(!within("../abc", &ids));
        assert!(!within("/abc", &ids));
        assert!(!within("other.jsonl", &ids));
        let moved = retarget(b"{\"type\":\"session\",\"cwd\":\"/x\"}\nrest", "/y");
        assert_eq!(moved, b"{\"type\":\"session\",\"cwd\":\"/y\"}\nrest");
        assert_eq!(
            split(Some("agent/m1/apple")),
            Some(("m1".into(), "apple".into()))
        );
        assert_eq!(split(Some("apple")), None);
    }
}
