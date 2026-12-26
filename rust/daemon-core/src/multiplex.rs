//! Multiplex's terminals on this machine: a Bot's terminal tools' requests (the wire's
//! multiplex op) taken to the process that has the terminal asked about, or to Multiplex's window (started,
//! if it isn't running) for a new one. Each such process listens on a socket of its own (its pid's:
//! baude_pipe::terminals_socket), for a line of JSON each, its answer a line of JSON; a terminal's id is its process's
//! pid and its number there.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{given, phones::Free};

use crate::state::os_text;

const START: Duration = Duration::from_secs(20);
const OPS: [&str; 7] = ["list", "open", "read", "type", "key", "wait", "close"];
const WAIT_MOST_S: f64 = 120.0;

/// What went wrong asking: a system error or what the process said.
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

fn say(e: &io::Error) -> String {
    if e.raw_os_error().is_some() {
        os_text(e, None)
    } else {
        e.to_string()
    }
}

/// An answer that's an error: what it says.
#[derive(Deserialize)]
struct Refused {
    #[serde(default, deserialize_with = "given::truthy_as")]
    error: Option<given::Said>,
}

/// A line of JSON to a process listening at path, its answer read (an object, its error said as one).
pub(crate) fn line_call<A: DeserializeOwned>(
    path: &Path,
    msg: &impl Serialize,
    timeout: Duration,
    gone: &str,
    what: &str,
) -> Result<A, Failed> {
    let mut out = crate::atomic::dumps(msg, None);
    out.push(b'\n');
    let raw = baude_pipe::ask_line(path, &out, timeout).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Failed::Gone(e),
        _ => Failed::Os(timed(&e)),
    })?;
    if raw.is_empty() {
        return Err(Failed::Os(gone.to_owned()));
    }
    let got: Value = serde_json::from_slice(&raw).map_err(|e| Failed::Value(e.to_string()))?;
    if !got.is_object() {
        return Err(Failed::Value(what.to_owned()));
    }
    let refused = Refused::deserialize(&got).map_err(|e| Failed::Value(e.to_string()))?;
    if let Some(given::Said(why)) = refused.error {
        return Err(Failed::Value(why));
    }
    A::deserialize(got).map_err(|e| Failed::Value(e.to_string()))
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
    let mut out = Vec::new();
    for (_, path) in baude_pipe::terminals_sockets(&crate::state::apps_runtime()).unwrap_or_default() {
        match ask(&path, &Op { op: "info" }, Duration::from_secs(3)) {
            Ok(info) => out.push((path, info)),
            // (a pipe goes with its process: nothing's left of it)
            Err(Failed::Gone(_)) if cfg!(unix) => {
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
) -> Result<Free, String> {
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
        return opened(&msg, checkout).map_err(Failed::said);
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
    let pid: u32 = pid
        .parse()
        .map_err(|_| format!("no terminal {}: an id is list_terminals'", crate::text::json_str(tid)))?;
    let path = baude_pipe::terminals_socket(&crate::state::apps_runtime(), pid).map_err(|e| say(&e))?;
    match ask(&path, &msg, Duration::from_secs_f64(15.0 + wait)) {
        Err(Failed::Gone(_)) => Err(format!(
            "no terminal {}: its process has gone (list_terminals: the ones there are)",
            tid.as_str().unwrap_or_default()
        )),
        other => other.map_err(Failed::said),
    }
}

/// A new terminal in Multiplex's window here, started (and shown) if none's running: what it said.
fn opened(msg: &Free, checkout: &Path) -> Result<Free, Failed> {
    let found = |list: Vec<(PathBuf, Info)>| list.into_iter().find(|(_, info)| info.opens);
    if let Some((path, _)) = found(processes()) {
        return ask(&path, msg, Duration::from_secs(30));
    }
    let log_path = crate::state::runtime_dir().join("multiplex/start.log");
    let mut proc = crate::state::start_companion("multiplex", "Multiplex", &["--empty"], checkout, &log_path)
        .map_err(|e| Failed::Os(say(&e)))?;
    let end = Instant::now() + START;
    while Instant::now() < end {
        if let Some((path, _)) = found(processes()) {
            baude_children::leave(proc);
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
    baude_children::leave(proc);
    Err(Failed::Os(format!(
        "Multiplex didn't start (its log: {})",
        log_path.display()
    )))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
    };

    /// What's made of a process's answer to a line.
    fn answered(answer: &'static str) -> Result<Free, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let answers = std::thread::spawn(move || {
            let (mut to, _) = listener.accept().unwrap();
            let _ = BufReader::new(to.try_clone().unwrap()).read_line(&mut String::new());
            to.write_all(answer.as_bytes()).unwrap();
        });
        let got = line_call::<Free>(&path, &serde_json::json!({}), Duration::from_secs(10), "gone", "not an object");
        answers.join().unwrap();
        got.map_err(Failed::said)
    }

    #[test]
    fn an_answers_error_is_said_as_it_is_and_an_empty_one_isnt_an_error() {
        assert!(answered("{\"error\": \"no such pane\"}\n").unwrap_err() == "no such pane");
        assert!(answered("{\"error\": {\"code\": 4}}\n").unwrap_err() == r#"{"code":4}"#);
        assert!(answered("[1]\n").unwrap_err() == "not an object");
        for empty in ["{\"error\": null}\n", "{\"error\": \"\"}\n", "{\"error\": {}}\n"] {
            assert_eq!(answered(empty).unwrap().len(), 1, "{empty}");
        }
    }
}
