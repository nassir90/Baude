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
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_baude-daemon"));
    cmd.args(["serve", "--name", "test", "--group", "test", "--state"])
        .arg(home.path().join("state"))
        .arg("--socket")
        .arg(socket)
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_STATE_HOME", home.path().join("state-home"))
        .env("BAUDE_RUNTIME_DIR", home.path().join("run"))
        .env("BAUDE_SSH", "false")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin:/bin");
    let mut child = cmd.spawn().unwrap();
    let mut banner = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut banner)
        .unwrap();
    let banner: Value = serde_json::from_str(&banner).unwrap();
    assert_eq!(banner["group"], "test");
    Daemon { child, _home: home }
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
        .env("BAUDE_RUNTIME_DIR", home.path().join("run"))
        .env("BAUDE_SSH", "false")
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
