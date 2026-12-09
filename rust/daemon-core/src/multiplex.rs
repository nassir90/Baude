//! Multiplex's terminals on this machine (baudelib/multiplexlink.py): a Bot's terminal tools' requests (the wire's
//! multiplex op) taken to the process that has the terminal asked about, or to Multiplex's window (started, as
//! Python, if it isn't running) for a new one. Each such process listens on a Unix socket of its own (its pid's), for
//! a line of JSON each, its answer a line of JSON; a terminal's id is its process's pid and its number there.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::phones::Free;

use crate::state::{os_text, own_dir, runtime_dir, uid};

const START: Duration = Duration::from_secs(20);
const OPS: [&str; 7] = ["list", "open", "read", "type", "key", "wait", "close"];
const WAIT_MOST_S: f64 = 120.0;

/// What went wrong asking: Python's OSError (said as it says it) or ValueError (what the process said).
pub(crate) enum Failed {
    Gone(io::Error),
    Os(String),
    Value(String),
}

impl Failed {
    pub fn said(self) -> String {
        match self {
            Failed::Gone(e) => os_text(&e, None),
            Failed::Os(s) | Failed::Value(s) => s,
        }
    }
}

/// Where the processes' sockets are: beside the host's own, or one in /tmp of this user's own where that's too long
/// a path for a socket.
fn folder() -> Result<PathBuf, Failed> {
    let mut base = crate::state::real(&runtime_dir().join("multiplex"));
    if base.join("4194304.sock").as_os_str().len() > 100 {
        base = PathBuf::from(format!("/tmp/multiplex-{}", uid()));
    } else {
        own_dir(&runtime_dir()).map_err(|e| Failed::Os(say(&e)))?;
    }
    own_dir(&base).map_err(|e| Failed::Os(say(&e)))?;
    Ok(base)
}

fn say(e: &io::Error) -> String {
    if e.raw_os_error().is_some() {
        os_text(e, None)
    } else {
        e.to_string()
    }
}

/// A line of JSON to a process listening at path, its answer read (an object, its error said as one): the same as
/// Python's socket ask.
#[cfg(unix)]
pub(crate) fn line_call<A: DeserializeOwned>(
    path: &Path,
    msg: &impl Serialize,
    timeout: Duration,
    gone: &str,
    what: &str,
) -> Result<A, Failed> {
    let mut s = UnixStream::connect(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Failed::Gone(e),
        _ => Failed::Os(say(&e)),
    })?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    let mut out = crate::atomic::dumps(msg, None);
    out.push(b'\n');
    s.write_all(&out).map_err(|e| Failed::Os(timed(&e)))?;
    let mut raw = Vec::new();
    BufReader::new(&s)
        .read_until(b'\n', &mut raw)
        .map_err(|e| Failed::Os(timed(&e)))?;
    if raw.is_empty() {
        return Err(Failed::Os(gone.to_owned()));
    }
    let got: Value = serde_json::from_slice(&raw).map_err(|e| Failed::Value(e.to_string()))?;
    if !got.is_object() {
        return Err(Failed::Value(what.to_owned()));
    }
    if crate::state::truthy(&got["error"]) {
        return Err(Failed::Value(match &got["error"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }));
    }
    A::deserialize(got).map_err(|e| Failed::Value(e.to_string()))
}

#[cfg(not(unix))]
pub(crate) fn line_call<A: DeserializeOwned>(
    _path: &Path,
    _msg: &impl Serialize,
    _timeout: Duration,
    _gone: &str,
    _what: &str,
) -> Result<A, Failed> {
    Err(Failed::Os("Multiplex isn't on Windows yet".into()))
}

fn timed(e: &io::Error) -> String {
    if matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ) {
        "timed out".to_owned()
    } else {
        say(e)
    }
}

fn ask<A: DeserializeOwned>(path: &Path, msg: &impl Serialize, timeout: Duration) -> Result<A, Failed> {
    line_call(
        path,
        msg,
        timeout,
        "lost the connection to the terminal before it answered",
        "its answer wasn't one",
    )
}

/// What a process says of itself (info), as far as it's read here: whether it's the one that opens new terminals.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Info {
    #[serde(deserialize_with = "crate::given::truthy")]
    opens: bool,
}

/// What list says, as far as it's read: its terminals (each Multiplex's own, passed on unread).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Listed {
    #[serde(deserialize_with = "crate::given::each")]
    terminals: Vec<Free>,
}

#[derive(Serialize)]
struct Op {
    op: &'static str,
}

/// [(path, its info)] for each process listening here; a socket whose process is gone is removed.
fn processes() -> Vec<(PathBuf, Info)> {
    let Ok(base) = folder() else {
        return Vec::new();
    };
    let mut names: Vec<String> = fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".sock"))
        .collect();
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let path = base.join(&name);
        match ask(&path, &Op { op: "info" }, Duration::from_secs(3)) {
            Ok(info) => out.push((path, info)),
            Err(Failed::Gone(_)) => {
                let _ = fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    out
}

/// A Bot's tool's request done here (blocking: on a thread of its own). bot: who's asking.
pub(crate) fn call(
    msg: &Free,
    bot: Option<&baude_wire::types::BotRef>,
    checkout: &Path,
    python: &str,
) -> Result<Free, String> {
    #[cfg(not(unix))]
    {
        let _ = (msg, bot, checkout, python);
        return Err("Multiplex isn't on Windows yet".into());
    }
    #[cfg(unix)]
    {
        let asked_op = msg.get("op").unwrap_or(&Value::Null);
        let op = asked_op.as_str().unwrap_or_default();
        if !OPS.contains(&op) {
            return Err(format!(
                "multiplex takes {}, not {}",
                OPS.join(", "),
                crate::text::json_str(asked_op)
            ));
        }
        let mut msg = msg.clone();
        if let Some(bot) = bot {
            msg.insert("bot".into(), serde_json::to_value(bot).unwrap_or_default());
        }
        if op == "list" {
            let mut terminals = Vec::new();
            for (path, _) in processes() {
                if let Ok(got) = ask::<Listed>(&path, &msg, Duration::from_secs(30)) {
                    terminals.extend(got.terminals.into_iter().map(|t| Value::Object(t.into_iter().collect())));
                }
            }
            return Ok(Free::from([("terminals".to_owned(), Value::Array(terminals))]));
        }
        if op == "open" {
            return opened(&msg, checkout, python).map_err(Failed::said);
        }
        let tid = msg.get("terminal").unwrap_or(&Value::Null);
        if !crate::state::truthy(tid) {
            return Err(format!("{op} needs a terminal (list_terminals' id)"));
        }
        let wait = if matches!(op, "wait" | "type" | "key") {
            let asked = match msg.get("timeout").unwrap_or(&Value::Null) {
                Value::Number(n) => n.as_f64().unwrap_or(30.0),
                Value::String(s) => s.parse().unwrap_or(30.0),
                _ => 30.0,
            };
            let asked = if asked == 0.0 { 30.0 } else { asked };
            asked.min(WAIT_MOST_S)
        } else {
            0.0
        };
        let pid = tid
            .as_str()
            .map(|t| t.split('.').next().unwrap_or_default())
            .unwrap_or_default();
        if pid.is_empty() || !pid.bytes().all(|c| c.is_ascii_digit()) {
            return Err(format!(
                "no terminal {}: an id is list_terminals'",
                crate::text::json_str(tid)
            ));
        }
        let path = folder().map_err(Failed::said)?.join(format!("{pid}.sock"));
        match ask(&path, &msg, Duration::from_secs_f64(15.0 + wait)) {
            Err(Failed::Gone(_)) => Err(format!(
                "no terminal {}: its process has gone (list_terminals: the ones there are)",
                tid.as_str().unwrap_or_default()
            )),
            other => other.map_err(Failed::said),
        }
    }
}

/// A new terminal in Multiplex's window here, started (and shown) if none's running: what it said.
fn opened(msg: &Free, checkout: &Path, python: &str) -> Result<Free, Failed> {
    let found = |list: Vec<(PathBuf, Info)>| list.into_iter().find(|(_, info)| info.opens);
    if let Some((path, _)) = found(processes()) {
        return ask(&path, msg, Duration::from_secs(30));
    }
    let base = folder()?;
    let log_path = base.join("start.log");
    let log = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&log_path)
        .map_err(|e| Failed::Os(say(&e)))?;
    let _ = python;
    let Some(exe) = crate::state::companion("multiplex") else {
        return Err(Failed::Value(
            "Multiplex isn't installed here (it comes with Baude's desktop: rust/BUILDING.md)"
                .to_owned(),
        ));
    };
    let mut command = Command::new(exe);
    command
        .arg("--empty")
        .current_dir(checkout)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| Failed::Os(say(&e)))?)
        .stderr(log);
    crate::platform::detach_std(&mut command);
    if let Some(dir) = std::env::var_os("BAUDE_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        command.env("BAUDE_RUNTIME_DIR", crate::state::real(Path::new(&dir)));
    }
    let mut proc = command.spawn().map_err(|e| Failed::Os(say(&e)))?;
    let end = Instant::now() + START;
    while Instant::now() < end {
        if let Some((path, _)) = found(processes()) {
            return ask(&path, msg, Duration::from_secs(30));
        }
        if let Ok(Some(_)) = proc.try_wait() {
            let said = fs::read_to_string(&log_path).unwrap_or_default();
            let last = said
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .last()
                .map(str::to_owned);
            return Err(Failed::Os(format!(
                "Multiplex couldn't start here{}",
                last.map(|l| format!(": {l}")).unwrap_or_default()
            )));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(Failed::Os(format!(
        "Multiplex didn't start (its log: {})",
        log_path.display()
    )))
}
