//! An agent run here for a caller on another host of the mesh, as baudelib/agentproxy.py's Run does it: a model the
//! caller can't reach as an API (Apple's, MLX's), run by its program (apple-claude, pi-claude) in an empty folder of
//! its own, with no tools of its own: its MCP servers are relays (mcp-relay) that connect to this host and are
//! carried to the caller. What it says goes back as out/err lines, then exit.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::process::ExitStatusExt,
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
use serde_json::{Value, json};

use crate::{
    models,
    server::{Host, Sender, Server, error, reply},
    state::id as is_id,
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
pub(crate) fn split(model: &Value) -> Option<(String, String)> {
    let rest = model.as_str()?.strip_prefix(models::AGENT)?;
    let (member, inner) = rest.split_once('/').unwrap_or((rest, ""));
    (is_id(&json!(member)).is_some() && !inner.is_empty())
        .then(|| (member.to_owned(), inner.to_owned()))
}

/// Can this machine run a model of Apple's or pi's (server.py's can_run, for what's run as an agent).
fn can_run(model: &str) -> bool {
    if models::SERVED.iter().any(|p| model.starts_with(p)) {
        return models::pi_installed();
    }
    crate::providers::runnable()
        .iter()
        .any(|m| m["value"] == model)
}

fn exe(program: &str) -> Option<PathBuf> {
    match program {
        "apple" => models::apple_exe(),
        _ => {
            let p = std::env::var_os("BAUDE_PI_CLAUDE")
                .filter(|s| !s.is_empty())
                .map_or_else(|| models::repo().join("pi-claude/pi-claude"), PathBuf::from);
            Some(p)
        }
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
    let style = baude_wire::py::Style {
        compact: true,
        ascii: false,
        ..Default::default()
    };
    let mut out = baude_wire::py::write(&head, style).into_bytes();
    out.extend_from_slice(rest);
    out
}

/// files (pack's) written under root, those of a session's (ids) only, each said to be cwd's. False if one wasn't.
fn unpack(root: &Path, files: &Value, ids: &[String], cwd: &str) -> bool {
    let mut ok = true;
    for (rel, data) in files.as_object().into_iter().flatten() {
        let Some(data) = data.as_str().filter(|_| within(rel, ids)) else {
            continue;
        };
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
    msg: &Value,
) -> Value {
    if server.setup.agents.by_conn.contains_key(&conn) {
        return error(msg, "this connection runs an agent already");
    }
    let model_v = msg.get("model").cloned().unwrap_or(Value::Null);
    let model = baude_wire::py::py_str(&model_v);
    let program = models::model_program(&model_v);
    if split(&model_v).is_some() || program == "claude" {
        return error(
            msg,
            format!("ValueError: not a model run as an agent here: {model}"),
        );
    }
    if !model_v.is_string() || !can_run(&model) {
        let said = crate::wording::say(
            "host_errors.cant_run",
            &[("host", json!(server.name())), ("model", model_v.clone())],
        );
        return error(msg, format!("ValueError: {said}"));
    }
    let Some(exe) = exe(program) else {
        return error(
            msg,
            "TypeError: expected str, bytes or os.PathLike object, not NoneType",
        );
    };
    let effort = (program == "pi")
        .then(|| {
            msg["effort"]
                .as_str()
                .filter(|e| !e.is_empty())
                .map(str::to_owned)
        })
        .flatten();
    let resume = is_id(&msg["resume"]).map(str::to_owned);
    let names: Vec<String> = msg["servers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| is_id(n).map(str::to_owned))
        .take(16)
        .collect();
    let (id, token) = (hex_token(8), hex_token(16));
    let folder = match tempfile_dir() {
        Ok(f) => f,
        Err(e) => {
            return error(
                msg,
                format!(
                    "{}: {}",
                    crate::state::os_error_name(&e),
                    crate::state::os_text(&e, None)
                ),
            );
        }
    };
    let ids: Vec<String> = match &resume {
        Some(r) if msg["persist"] != false && program == "pi" => vec![r.clone()],
        _ => vec![],
    };
    let sessions = folder.join("sessions");
    let told = msg["cwd"].as_str().unwrap_or("").to_owned();
    let real = std::fs::canonicalize(&folder).unwrap_or_else(|_| folder.clone());
    if !ids.is_empty() && !unpack(&sessions, &msg["sessions"], &ids, &real.to_string_lossy()) {
        let _ = std::fs::remove_dir_all(&folder);
        return error(
            msg,
            format!(
                "ValueError: {}",
                crate::wording::say("agent_proxy.pi_not_written", &[])
            ),
        );
    }
    let python =
        crate::agent::executable(Path::new("python3")).unwrap_or_else(|| PathBuf::from("python3"));
    let headless = models::repo().join("baude_headless.py");
    let servers: serde_json::Map<String, Value> = names
        .iter()
        .map(|n| {
            (
                n.clone(),
                json!({"command": python,
        "args": [headless, "mcp-relay", "--socket", socket, id, n, token]}),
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
        baude_wire::py::dumps(&cfg),
    ]);
    if let Some(s) = msg["system_prompt"].as_str() {
        args.extend(["--system-prompt".into(), s.to_owned()]);
    }
    if let Some(s) = msg["append_system_prompt"]
        .as_str()
        .filter(|_| program == "pi")
    {
        args.extend(["--append-system-prompt".into(), s.to_owned()]);
    }
    if msg["persist"] == false {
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
            return error(
                msg,
                format!(
                    "{}: {}",
                    crate::state::os_error_name(&e),
                    crate::state::os_text(&e, Some(&exe))
                ),
            );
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
            let code = status.map_or(-1, |s| s.code().unwrap_or_else(|| -s.signal().unwrap_or(0)));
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
    reply(msg, "agent_started", json!({"run": id}))
}

fn tempfile_dir() -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    for _ in 0..100 {
        let p = base.join(format!("baude-agent-{}", hex_token(4)));
        match std::fs::create_dir(&p) {
            Ok(()) => {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))?;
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
        if !baude_wire::py::strip(&line).is_empty() {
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
                server.send(relay, json!({"op": "mcp_line", "line": line}));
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
pub(crate) fn relay(server: &mut Server, conn: u64, msg: &Value) -> Option<u64> {
    let id = msg["run"].as_str()?.to_owned();
    let run = server.setup.agents.runs.get_mut(&id)?;
    if msg["token"].as_str() != Some(run.token.as_str()) || is_id(&msg["name"]).is_none() {
        return None;
    }
    let n = RELAY_NUMBERS.fetch_add(1, Ordering::Relaxed);
    run.relays.insert(n, conn);
    let _ = run
        .tx
        .send(json!({"op": "mcp_open", "conn": n, "name": msg["name"]}));
    server.setup.agents.relays.insert(conn, (id, n));
    Some(n)
}

/// mcp_line from a relay's connection: carried to its run's caller. None if conn isn't a relay.
pub(crate) fn relay_line(server: &Server, conn: u64, msg: &Value) -> Option<()> {
    let (id, n) = server.setup.agents.relays.get(&conn)?;
    if let (Some(run), Some(line)) = (server.setup.agents.runs.get(id), msg["line"].as_str())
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
    // SAFETY: signals to the run's own program, which this host started.
    unsafe { libc::kill(run.pid, libc::SIGTERM) };
    let pid = run.pid;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        // (still there: killed; reaped by its reader)
        if unsafe { libc::kill(pid, 0) } == 0 {
            unsafe { libc::kill(pid, libc::SIGKILL) };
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
pub(crate) fn blockers(server: &Server) -> Vec<Value> {
    server
        .setup
        .agents
        .runs
        .values()
        .map(|run| {
            let mut b = json!({"kind": "agent", "name": run.model});
            if let Some(chat) = &run.chat {
                b["session"] = json!(chat);
            }
            let host = run.member.as_deref().map_or("?".to_owned(), |m| {
                server.mesh.name(server.id(), server.name(), m)
            });
            if let Some(m) = &run.member {
                b["host"] = json!(m);
            }
            b["what"] = json!(crate::wording::say(
                "hosts.restart_agent",
                &[("model", json!(run.model)), ("host", json!(host))]
            ));
            b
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
            split(&json!("agent/m1/apple")),
            Some(("m1".into(), "apple".into()))
        );
        assert_eq!(split(&json!("apple")), None);
    }
}
