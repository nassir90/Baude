//! Terminals from end to end, by the programs themselves: one a host runs for a page of Baude's, and, with a built
//! Multiplex (BAUDE_TEST_MULTIPLEX, its program), the ones a Bot opens, reads, types in and closes through its host.
//! (Multiplex's window is on the screen, so that part's .github/workflows/windows-check.yml's.)

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use baude_wire::types::{BotRef, Multiplex, MultiplexOp, MultiplexReply};
use client_core::{
    connection::{Client, Connection, Endpoint, Identity},
    terminal::{
        hosted::{HostedOpen, HostedPty},
        pty::{Pty, PtyEvent},
    },
};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

mod common;
use common::{at_home, host};

/// Types as the shell here takes it: what it writes isn't in the line itself.
const SAY: &str = if cfg!(windows) { "'he' + 'llo'" } else { "printf 'he%s\\n' llo" };

/// A tool's call, as the host has it from a Bot's: what's said, or why not.
async fn tool(client: &Client, call: Value) -> Result<BTreeMap<String, Value>, String> {
    let ask = Multiplex {
        op: MultiplexOp::Value,
        req: None,
        trace: None,
        bot: Some(BotRef { id: "1234567890abcdef1234567890abcdef".into(), name: Some(Some("Example".into())) }),
        call: Some(call.as_object().unwrap().clone().into_iter().collect()),
    };
    let began = Instant::now();
    let reply = client.call_or_error::<Multiplex, MultiplexReply>(&ask).await.unwrap();
    let got = reply.map(|reply| reply.result.unwrap()).map_err(|e| e.error);
    println!("{call}: {} ms: {}", began.elapsed().as_millis(), json!(got));
    got
}

/// What a terminal draws till its program ends or `enough` of it: that, and its status. (What a console asks the
/// terminal it's in as it starts, where the cursor is, is answered, as a page of Baude's does.)
async fn drawn(pty: &HostedPty, events: &mut UnboundedReceiver<PtyEvent>, enough: &str) -> (String, Option<i32>) {
    let mut out = String::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(60), events.recv()).await {
            Err(_) => panic!("not in a minute; so far: {out:?}"),
            Ok(None) => panic!("the terminal went; so far: {out:?}"),
            Ok(Some(PtyEvent::Failed(why))) => panic!("{why}"),
            Ok(Some(PtyEvent::Exited(status, _))) => return (out, Some(status)),
            Ok(Some(PtyEvent::Opened(_))) => {}
            Ok(Some(PtyEvent::Output(data))) => {
                let data = String::from_utf8_lossy(&data).into_owned();
                if data.contains("\x1b[6n") {
                    pty.write(b"\x1b[1;1R");
                }
                out += &data;
                if !enough.is_empty() && out.contains(enough) {
                    return (out, None);
                }
            }
        }
    }
}

async fn a_hosts_terminals(endpoint: &Endpoint) {
    let open = |argv: Option<Vec<String>>| {
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let open = HostedOpen { argv, columns: 80, rows: 24, ..HostedOpen::default() };
        (HostedPty::start(&tokio::runtime::Handle::current(), endpoint.clone(), Identity::default(), open, tx), events)
    };
    // (a program's last words come, and then its status)
    let (pty, mut events) = open(Some(baude_children::shell::running(&format!("{SAY}; exit 3"))));
    let (out, status) = drawn(&pty, &mut events, "").await;
    println!("a program: {status:?} {out:?}");
    assert!(out.contains("hello"), "{out:?}");
    assert_eq!(status, Some(3));

    // (the user's shell, none asked for)
    let (pty, mut events) = open(None);
    pty.write(format!("{SAY}\r").as_bytes());
    drawn(&pty, &mut events, "hello").await;
    pty.write(b"exit 4\r");
    assert_eq!(drawn(&pty, &mut events, "").await.1, Some(4));

    // (one that isn't there: it says so, and has ended)
    let (pty, mut events) = open(Some(vec!["no-such-program".into()]));
    let (out, status) = drawn(&pty, &mut events, "").await;
    println!("one that isn't there: {status:?} {out:?}");
    assert!(out.contains("no-such-program") && status == Some(127), "{status:?} {out:?}");
}

/// A Multiplex left by a test that failed, ended: its host started it as a program of its own.
struct Ended(PathBuf);

impl Drop for Ended {
    fn drop(&mut self) {
        for (pid, _) in baude_pipe::terminals_sockets(&self.0).unwrap_or_default() {
            println!("left running: {pid}");
            let pid = pid.to_string();
            let mut kill = if cfg!(windows) { Command::new("taskkill") } else { Command::new("kill") };
            let _ = if cfg!(windows) { kill.args(["/F", "/PID", &pid]) } else { kill.arg(&pid) }.status();
        }
    }
}

async fn a_bots_terminals(client: &Client, home: &Path, multiplex: &Path) {
    let listed = async || -> Vec<Value> { serde_json::from_value(tool(client, json!({"op": "list"})).await.unwrap()["terminals"].clone()).unwrap() };
    assert!(listed().await.is_empty());

    // (none's running: its host starts it)
    let opened = tool(client, json!({"op": "open", "title": "Work"})).await.unwrap();
    let id = opened["id"].as_str().unwrap().to_owned();
    assert_eq!((&opened["running"], &opened["title"]), (&json!(true), &json!("Work")));
    let to = |op: &str, more: Value| {
        let mut call = json!({"op": op, "terminal": id});
        call.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        call
    };
    tool(client, to("type", json!({"text": SAY, "enter": true}))).await.unwrap();
    let waited = tool(client, to("wait", json!({"pattern": "(?m)^hello$", "timeout": 30}))).await.unwrap();
    assert_eq!(waited["matched"], json!("hello"));
    assert!(tool(client, to("read", json!({}))).await.unwrap()["screen"].as_str().unwrap().contains("hello"));
    // (a program stopped with Ctrl+C, and the shell there again)
    let long = if cfg!(windows) { "ping -n 600 127.0.0.1" } else { "sleep 600" };
    tool(client, to("type", json!({"text": long, "enter": true}))).await.unwrap();
    tool(client, to("key", json!({"keys": "ctrl+c"}))).await.unwrap();
    let after = if cfg!(windows) { "'af' + 'ter'" } else { "printf 'af%s\\n' ter" };
    tool(client, to("type", json!({"text": after, "enter": true}))).await.unwrap();
    let waited = tool(client, to("wait", json!({"pattern": "(?m)^after$", "timeout": 30}))).await.unwrap();
    assert_eq!(waited["matched"], json!("after"));

    // (a second, in the same window; its status is read once it's ended)
    let second = tool(client, json!({"op": "open", "command": format!("{SAY}; exit 3"), "cwd": home})).await.unwrap();
    let other = second["id"].as_str().unwrap();
    assert_eq!(other.split('.').next(), id.split('.').next());
    let end = Instant::now() + Duration::from_secs(30);
    let ended = loop {
        let read = tool(client, json!({"op": "read", "terminal": other})).await.unwrap();
        if read["running"] == json!(false) {
            break read;
        }
        assert!(Instant::now() < end, "it hasn't ended");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(ended["exit_status"], json!(3 << 8));
    assert!(ended["screen"].as_str().unwrap().contains("hello"));
    assert_eq!(listed().await.len(), 2);

    // (Multiplex started again: a tab in the one that's open)
    let again = at_home(multiplex, home).args(["--title", "Again"]).env("BAUDE_NO_DOCK", "1").output().unwrap();
    assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stderr));
    let now = listed().await;
    assert_eq!(now.len(), 3);
    assert!(now.iter().any(|t| t["title"] == json!("Again")));

    // (each closed, the ones with a program running too: with its last, Multiplex goes)
    for terminal in now {
        tool(client, json!({"op": "close", "terminal": terminal["id"]})).await.unwrap();
    }
    let end = Instant::now() + Duration::from_secs(30);
    while !listed().await.is_empty() || !baude_pipe::terminals_sockets(&home.join("run")).unwrap().is_empty() {
        assert!(Instant::now() < end, "they're still there");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let gone = tool(client, to("read", json!({}))).await.unwrap_err();
    assert!(gone.contains("its process has gone"), "{gone}");
}

#[test]
fn terminals_are_opened_typed_in_read_and_closed() {
    // (a socket's path is short, or it can't be one)
    #[cfg(unix)]
    let folder = tempfile::tempdir_in("/tmp").unwrap();
    #[cfg(windows)]
    let folder = tempfile::tempdir().unwrap();
    // (as its host has it: how long a socket's path is says where it's put)
    #[cfg(unix)]
    let home = &folder.path().canonicalize().unwrap();
    #[cfg(windows)]
    let home = folder.path();
    // SAFETY: the one test of this program, before it starts a thread.
    unsafe { std::env::set_var("BAUDE_RUNTIME_DIR", home.join("run")) };
    let multiplex = std::env::var_os("BAUDE_TEST_MULTIPLEX").map(PathBuf::from);
    let socket = home.join("run/host.sock");
    let _host = host(home, &socket, |host| {
        host.env("BAUDE_NO_DOCK", "1").env("BAUDE_UPDATE", "0");
        // (this machine's own may ask things as it starts in a home that's new)
        #[cfg(unix)]
        host.env("SHELL", "/bin/sh");
        if let Some(multiplex) = &multiplex {
            assert!(multiplex.is_file(), "{}", multiplex.display());
            host.env("BAUDE_MULTIPLEX_BIN", multiplex);
        }
    });
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let endpoint = Endpoint::Unix(socket);
    // (a host just started on a busy machine may be slow to its first answer)
    let connection = runtime.block_on(async {
        let began = Instant::now();
        loop {
            match Connection::connect(&endpoint, &Identity::default()).await {
                Ok(connection) => {
                    println!("the host's first answer: {} ms", began.elapsed().as_millis());
                    break connection;
                }
                Err(why) => assert!(began.elapsed() < Duration::from_secs(60), "{why}"),
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    runtime.block_on(a_hosts_terminals(&endpoint));
    let Some(multiplex) = multiplex else {
        return println!("the rest skipped: BAUDE_TEST_MULTIPLEX names no Multiplex");
    };
    let _left = Ended(home.join("run"));
    runtime.block_on(a_bots_terminals(&connection.client, home, &multiplex));
}
