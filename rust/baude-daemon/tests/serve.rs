//! The daemon served on a socket in a private folder of its own, as a head talks to it.

#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::time::Duration;
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
};

use serde_json::{Value, json};

struct Daemon {
    child: Child,
    _home: tempfile::TempDir,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(home: tempfile::TempDir, socket: &Path) -> Daemon {
    let child = spawn(home.path(), socket);
    Daemon { child, _home: home }
}

impl Daemon {
    /// Its host ended outright and started again, on the same folder.
    #[cfg(unix)]
    fn restart(&mut self, socket: &Path) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.child = spawn(self._home.path(), socket);
    }
}

fn spawn(home: &Path, socket: &Path) -> Child {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_baude-daemon"));
    cmd.args(["serve", "--name", "test", "--group", "test", "--state"])
        .arg(home.join("state"))
        .arg("--socket")
        .arg(socket)
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state-home"))
        // (set on some Linux desktops: that user's own accounts and settings would be read and written)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("BAUDE_RUNTIME_DIR", home.join("run"))
        .env("BAUDE_SSH", "false")
        // (the site isn't asked for newer themes)
        .env("BAUDE_THEME_SITE", "0")
        // (run from a Claude Code chat, its folder's: that user's own chats would be listed)
        .env_remove("CLAUDE_CONFIG_DIR")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin:/bin");
    #[cfg(unix)]
    if home.join("tools/gh").exists() {
        cmd.env("BAUDE_GH", home.join("tools/gh"))
            .env("PATH", format!("{}/tools:/usr/bin:/bin", home.display()));
    }
    if home.join("codex").exists() {
        cmd.env("BAUDE_CODEX", home.join("codex"));
    }
    if home.join("claude").exists() {
        cmd.env("BAUDE_CLAUDE", home.join("claude"))
            .env("FAKE_ANSWERS", r#"{"hello":"ok","again":"ok"}"#)
            .env("FAKE_CLAUDE_LOG", home.join("agent.log"));
    }
    let mut child = cmd.spawn().unwrap();
    let mut banner = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut banner)
        .unwrap();
    let banner: Value = serde_json::from_str(&banner).unwrap();
    assert_eq!(banner["group"], "test");
    child
}

#[cfg(unix)]
fn ask(stream: &mut UnixStream, reader: &mut impl BufRead, line: &str) -> Value {
    stream.write_all(line.as_bytes()).unwrap();
    stream.write_all(b"\n").unwrap();
    loop {
        let mut answer = String::new();
        reader.read_line(&mut answer).unwrap();
        let answer: Value = serde_json::from_str(&answer).unwrap();
        if answer["op"] != "ping" && answer.get("req").is_some() {
            return answer;
        }
    }
}

#[cfg(unix)]
#[test]
fn a_head_is_answered_and_an_unknown_op_refused() {
    let home = tempfile::tempdir().unwrap();
    let run = home.path().join("run");
    let socket = run.join("host.sock");
    let _daemon = serve(home, &socket);
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());

    let hello = ask(
        &mut stream,
        &mut reader,
        r#"{"op":"hello","client":"test","req":1}"#,
    );
    assert_eq!(hello["op"], "hello");
    assert_eq!(hello["server"]["name"], "test");
    assert_eq!(hello["server"]["version"], json!(baude_wire_version()));

    let unknown = ask(&mut stream, &mut reader, r#"{"op":"nope","req":2}"#);
    assert_eq!(unknown["req"], 2);
    assert_eq!(unknown["code"], "unsupported_operation");

    // A request number wider than i64 comes back as it was sent.
    let wide = ask(
        &mut stream,
        &mut reader,
        r#"{"op":"stop","session":"x","req":184467440737095516160}"#,
    );
    assert_eq!(wide["error"], "no session x");
    assert_eq!(wide["req"].to_string(), "184467440737095516160");

    let missing = ask(&mut stream, &mut reader, r#"{"op":"stop","req":3}"#);
    assert_eq!(missing["code"], "invalid_data_type");
    assert_eq!(missing["detail"], "stop: missing field `session`");
}

#[cfg(windows)]
#[test]
fn a_head_is_answered_over_a_named_pipe_on_windows() {
    use std::path::PathBuf;
    let home = tempfile::tempdir().unwrap();
    let pipe = PathBuf::from(format!(r"\\.\pipe\baude-test-{}", std::process::id()));
    let _daemon = serve(home, &pipe);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        use tokio::net::windows::named_pipe::ClientOptions;
        let client = ClientOptions::new().open(&pipe).unwrap();
        let (r, mut w) = tokio::io::split(client);
        let mut lines = tokio::io::BufReader::new(r).lines();
        w.write_all(b"{\"op\":\"hello\",\"client\":\"test\",\"req\":1}\n")
            .await
            .unwrap();
        w.flush().await.unwrap();
        let hello: Value = loop {
            let line = lines.next_line().await.unwrap().unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["op"] != "ping" && v.get("req").is_some() {
                break v;
            }
        };
        assert_eq!(hello["op"], "hello");
        assert_eq!(hello["server"]["name"], "test");
        assert_eq!(hello["server"]["version"], json!(baude_wire_version()));
    });
}

#[cfg(unix)]
#[test]
fn a_socket_in_a_shared_folder_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_baude-daemon"))
        .args(["serve", "--socket", "/tmp/baude-test.sock", "--state"])
        .arg(home.path().join("state"))
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("/tmp isn't a folder of this user's own")
    );
}

fn baude_wire_version() -> i64 {
    daemon_core::wire::constants::VERSION as i64
}

/// A host on a state folder of its own, with no --socket, serves on a socket in that folder (never this user's own)
/// and is in no mesh: a link is refused, so a test host can't join the real mesh.
#[cfg(unix)]
#[test]
fn a_host_on_its_own_state_is_in_no_mesh() {
    let home = tempfile::tempdir().unwrap();
    let state = home.path().join("state");
    let mut child = Command::new(env!("CARGO_BIN_EXE_baude-daemon"))
        .args(["serve", "--name", "test", "--state"])
        .arg(&state)
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_STATE_HOME", home.path().join("state-home"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("BAUDE_RUNTIME_DIR", home.path().join("run"))
        .env("BAUDE_SSH", "false")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env("PATH", "/usr/bin:/bin")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut banner = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut banner).unwrap();
    let daemon = Daemon { child, _home: home };
    let banner: Value = serde_json::from_str(&banner).unwrap();
    let socket = state.join("host.sock");
    assert_eq!(banner["socket"], json!(socket));
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    ask(&mut stream, &mut reader, r#"{"op":"hello","client":"test","req":1}"#);
    let link = ask(
        &mut stream,
        &mut reader,
        r#"{"op":"link","where":{"via":"ssh","dest":"me@far"},"req":2}"#,
    );
    assert!(link["error"].as_str().is_some_and(|e| e.contains("--mesh")), "{link}");
    drop(daemon);
}

/// A fresh CLI can answer initialize from yesterday's cache while updating it in the background.
/// A subscribed picker must see the second answer without a chat, a reconnect or a user prompt.
#[cfg(unix)]
#[test]
fn claude_models_refresh_without_a_chat() {
    use std::{fs, os::unix::fs::PermissionsExt};

    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let cli = home.path().join("claude");
    fs::write(&cli, r#"#!/bin/sh
set -eu
case " $* " in *" --safe-mode "*) ;; *) exit 1 ;; esac
case " $* " in *" --no-session-persistence "*) ;; *) exit 1 ;; esac
read -r request
echo "$request" >> "$HOME/requests"
if read -r extra; then exit 1; fi
minor=$(wc -l < "$HOME/requests")
echo '{"type":"control_response","response":{"request_id":"models","subtype":"success","response":{"models":[{"value":"opus","displayName":"Opus","resolvedModel":"claude-opus-5-'$((4+minor))'","supportsEffort":true}]}}}'
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let requests = home.path().join("requests");
    let _daemon = serve(home, &socket);
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(12)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    ask(
        &mut stream,
        &mut reader,
        r#"{"op":"hello","client":"test","req":1}"#,
    );
    stream
        .write_all(b"{\"op\":\"subscribe\",\"req\":2}\n")
        .unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        assert!(std::time::Instant::now() < until, "no updated Claude list");
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let event: Value = serde_json::from_str(&line).unwrap();
        let model = &event["server"]["init"]["models"][0];
        if model["resolvedModel"] == "claude-opus-5-6" {
            assert_eq!(model["displayName"], "Opus 5.6");
            assert_eq!(model["supportsEffort"], true);
            assert_eq!(event["server"]["models"][0]["value"], "opus");
            assert_eq!(event["server"]["models"][0]["displayName"], "Opus 5.6");
            break;
        }
    }
    let lines = fs::read_to_string(requests).unwrap();
    assert_eq!(lines.lines().count(), 2);
    for line in lines.lines() {
        let request: Value = serde_json::from_str(line).unwrap();
        assert_eq!(request["request"]["subtype"], "initialize");
    }
}

#[cfg(unix)]
#[path = "serve/first_message.rs"]
mod first_message;

#[cfg(unix)]
#[path = "serve/start_waits.rs"]
mod start_waits;

#[cfg(unix)]
#[path = "serve/lost_answer.rs"]
mod lost_answer;

#[cfg(unix)]
#[path = "serve/sign_in_card.rs"]
mod sign_in_card;

#[cfg(unix)]
#[path = "serve/account_mid_turn.rs"]
mod account_mid_turn;

#[cfg(unix)]
#[path = "serve/permission_mode.rs"]
mod permission_mode;

#[cfg(unix)]
#[path = "serve/themes_in_turn.rs"]
mod themes_in_turn;

#[cfg(unix)]
#[path = "serve/terminals_shared.rs"]
mod terminals_shared;

#[cfg(unix)]
#[path = "serve/transcripts_read.rs"]
mod transcripts_read;

#[cfg(unix)]
#[path = "serve/panes.rs"]
mod panes;

#[cfg(unix)]
#[path = "serve/subscribe_at_once.rs"]
mod subscribe_at_once;

/// One that subscribed with changes is sent all the chats once, then only the one renamed and the id of one deleted.
#[cfg(unix)]
#[test]
fn a_head_that_takes_changes_is_sent_only_what_changed() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let sessions = home.path().join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let id = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
    for n in 1..=3 {
        let meta = json!({"id": id(n), "cwd": home.path(), "title": format!("Chat {n}"), "created": n});
        std::fs::write(sessions.join(format!("{}.json", id(n))), meta.to_string()).unwrap();
    }
    let _daemon = serve(home, &socket);
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(12))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let hello = ask(&mut stream, &mut reader, r#"{"op":"hello","client":"test","req":1}"#);
    assert_eq!(hello["server"]["lists_changes"], true);
    let answer = ask(&mut stream, &mut reader, r#"{"op":"subscribe","archived":true,"changes":true,"req":2}"#);
    assert_eq!(answer["sessions"].as_array().unwrap().len(), 3);
    // (what it's told until one says what's looked for: never every chat again)
    let mut told = |line: Value, is: &dyn Fn(&Value) -> bool| {
        stream.write_all(format!("{line}\n").as_bytes()).unwrap();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let said: Value = serde_json::from_str(&line).unwrap();
            assert!(said["op"] != "sessions" || said.get("sessions").is_none(), "every chat again: {line}");
            if said["op"] == "sessions" && is(&said) {
                return said;
            }
        }
    };
    let renamed = told(json!({"op": "rename", "session": id(2), "title": "Renamed", "req": 3}), &|said| said.get("changed").is_some());
    let changed = renamed["changed"].as_array().unwrap();
    assert_eq!((changed.len(), &changed[0]["id"], &changed[0]["title"]), (1, &json!(id(2)), &json!("Renamed")));
    let deleted = told(json!({"op": "delete", "session": id(3), "req": 4}), &|said| said.get("gone").is_some());
    assert_eq!(deleted["gone"], json!([id(3)]));
}
