//! A daemon that follows the site's feed, held from restarting by work going on it, as releases keep coming
//! (BaudeInternal#752). Its own folders, socket and feed; the releases are scripts that note they were started, then
//! run the daemon under test.
#![cfg(unix)]

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    os::unix::{fs::{MetadataExt, PermissionsExt}, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// An isolated host on version code 10, looking at its feed every second.
struct Host {
    child: Child,
    cmd: Command,
    home: tempfile::TempDir,
    files: Files,
    target: String,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A release of that version code: started as a host (not tried in its sandbox, whose environment is cleared), it
/// notes its code in BAUDE_TEST_LANDED.
fn script(code: u64) -> String {
    format!(
        "#!/bin/sh\n[ \"$1\" = serve ] && [ -n \"$BAUDE_TEST_LANDED\" ] && echo {code} >> \"$BAUDE_TEST_LANDED\"\nexec '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_baude-daemon")
    )
}

fn executable(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn serve_files(files: Files) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) <= 2 {
                    break;
                }
            }
            let body = files.lock().unwrap().get(&path).cloned();
            let status = if body.is_some() { "200 OK" } else { "404 Not Found" };
            let body = body.unwrap_or_default();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    at
}

impl Host {
    fn start(envs: &[(&str, &str)]) -> Host {
        Host::start_as(envs, |folder| {
            executable(&folder.join("baude-daemon"), &script(10));
            json!({"follows": "site", "version_code": 10, "version_name": "c10"})
        })
    }

    /// A host with what `install` puts in its daemon folder, and the install.json it gives.
    fn start_as(envs: &[(&str, &str)], install: impl FnOnce(&Path) -> Value) -> Host {
        let home = tempfile::Builder::new().prefix("bd752").tempdir_in("/tmp").unwrap();
        let said = Command::new(env!("CARGO_BIN_EXE_baude-daemon")).arg("--version").output().unwrap();
        let said = String::from_utf8(said.stdout).unwrap();
        let target = said.trim().trim_end_matches(')').rsplit(' ').next().unwrap().to_owned();
        let files = Files::default();
        let feed = serve_files(files.clone());
        let folder = home.path().join("data/baude/daemon");
        std::fs::create_dir_all(&folder).unwrap();
        let installed = install(&folder);
        std::fs::write(folder.join("install.json"), installed.to_string()).unwrap();
        let mut cmd = Command::new(folder.join("baude-daemon"));
        cmd.args(["serve", "--name", "test", "--group", "test", "--auto-update", "--state"])
            .arg(home.path().join("state"))
            .arg("--socket")
            .arg(home.path().join("s"))
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_DATA_HOME", home.path().join("data"))
            .env("XDG_STATE_HOME", home.path().join("state-home"))
            .env("BAUDE_RUNTIME_DIR", home.path().join("run"))
            .env("BAUDE_SSH", "false")
            .env("BAUDE_DAEMON_FEED", format!("{feed}/apps/baude-daemon.json"))
            .env("BAUDE_DAEMON_LOOK_S", "1")
            .env("BAUDE_TEST_LANDED", home.path().join("landed"))
            .env("PATH", "/usr/bin:/bin")
            .env_remove("BAUDE_UPDATE")
            .env_remove("BAUDE_CHECKOUT")
            .env_remove("CLAUDE_CONFIG_DIR")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let child = cmd.spawn().unwrap();
        let host = Host { child, cmd, home, files, target };
        host.listening();
        host
    }

    fn listening(&self) {
        assert!(until(20, || UnixStream::connect(self.home.path().join("s")).is_ok()), "it never listened");
    }

    /// Force Restart, and the host up again: on a socket of its own, the one before still there a moment as it stops.
    fn force_restart(&self) {
        let socket = || std::fs::metadata(self.home.path().join("s")).ok().map(|m| (m.ino(), m.ctime(), m.ctime_nsec()));
        let before = socket();
        self.ask(&json!({"op": "restart", "do": "now", "req": 1}));
        assert!(until(20, || socket().is_some_and(|now| Some(now) != before)), "it never came back");
        self.listening();
    }

    /// It dies where it stands, and is started again (a service manager's part).
    fn crash(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.child = self.cmd.spawn().unwrap();
        self.listening();
    }

    /// The feed offers this version from now on.
    fn offer(&self, code: u64) {
        let name = format!("baude-daemon-{code}");
        let dir = self.home.path().join("made");
        executable(&dir.join(&name).join("baude-daemon"), &script(code));
        let tar = dir.join(format!("{code}.tar.gz"));
        assert!(Command::new("tar").arg("-czf").arg(&tar).arg("-C").arg(&dir).arg(&name).status().unwrap().success());
        let body = std::fs::read(&tar).unwrap();
        let sum = Command::new("/usr/bin/env").args(["sh", "-c", "sha256sum \"$1\" 2>/dev/null || shasum -a 256 \"$1\"", "sh"]).arg(&tar).output().unwrap();
        let sum = String::from_utf8(sum.stdout).unwrap().split_whitespace().next().unwrap().to_owned();
        let feed = json!({"daemons": [{"target": self.target, "versionCode": code, "versionName": format!("c{code}"),
            "file": format!("{code}.tar.gz"), "size": body.len(), "sha256": sum}]});
        let mut files = self.files.lock().unwrap();
        files.insert(format!("/apps/{code}.tar.gz"), body);
        files.insert("/apps/baude-daemon.json".into(), feed.to_string().into_bytes());
    }

    fn folder(&self) -> PathBuf {
        self.home.path().join("data/baude/daemon")
    }

    fn installed(&self) -> Value {
        std::fs::read(self.folder().join("install.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// The versions started as the host, in order.
    fn landed(&self) -> Vec<u64> {
        let text = std::fs::read_to_string(self.home.path().join("landed")).unwrap_or_default();
        text.lines().map(|l| l.parse().unwrap()).collect()
    }

    fn ask(&self, line: &Value) -> Value {
        ask(&self.connect(), line)
    }

    fn connect(&self) -> UnixStream {
        let stream = UnixStream::connect(self.home.path().join("s")).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream
    }

    /// A terminal someone's at: a restart waits for it while the connection's open.
    fn busy(&self) -> UnixStream {
        let stream = self.connect();
        let opened = ask(&stream, &json!({"op": "terminal", "req": 1, "argv": ["/bin/sleep", "600"]}));
        assert_eq!(opened["op"], "terminal_opened", "{opened}");
        stream
    }
}

fn ask(mut stream: &UnixStream, line: &Value) -> Value {
    writeln!(stream, "{line}").unwrap();
    let mut reader = BufReader::new(stream);
    loop {
        let mut answer = String::new();
        assert!(reader.read_line(&mut answer).unwrap() > 0, "the host hung up");
        let answer: Value = serde_json::from_str(&answer).unwrap();
        if answer.get("req").is_some() {
            return answer;
        }
    }
}

fn until(secs: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Five releases while the host's busy: each is taken in place of the one waiting, Update says one's waiting, the one
/// kept to roll back to stays the one running, and the restart, once it's free, lands on the newest.
#[test]
fn a_busy_host_keeps_up_with_the_site_and_restarts_once_onto_the_newest() {
    let host = Host::start(&[]);
    let busy = host.busy();
    let mut taken = vec![];
    for code in 11..=15 {
        host.offer(code);
        if until(60, || host.installed()["version_code"] == code) {
            taken.push(code);
        }
    }
    // (install.json says it a moment before the restart does)
    let waiting_for = || host.ask(&json!({"op": "hello", "req": 1}))["server"]["restart"]["to"].clone();
    until(20, || waiting_for() == "c15");
    let waiting = waiting_for();
    // (the one call Mesh and the restart dialog read says it too, and what a restart forced would stop)
    let status = host.ask(&json!({"op": "restart_status", "req": 4}));
    assert_eq!((&status["to"], &status["pending"]), (&json!("c15"), &json!(true)), "{status}");
    assert_eq!(status["blockers"].as_array().map(Vec::len), Some(1), "{status}");
    // (pressed twice: with nothing newer than the one waiting, it's that one still, not "on the newest already")
    host.ask(&json!({"op": "update", "req": 2}));
    let update = host.ask(&json!({"op": "update", "req": 3}));
    let previous = std::fs::read_to_string(host.folder().join("baude-daemon.previous")).unwrap_or_default();
    let installed = host.installed();
    assert_eq!(host.landed(), [10], "restarted under work");
    drop(busy);
    until(60, || host.landed().len() > 1);
    let landed = host.landed();
    println!(
        "offers 5, taken {} {taken:?}; waiting for {}; Update again: {}; landed on {landed:?}",
        taken.len(),
        waiting,
        update.get("to").or(update.get("error")).unwrap_or(&Value::Null),
    );
    assert_eq!(taken, [11, 12, 13, 14, 15]);
    assert_eq!(waiting, "c15");
    assert_eq!((&update["op"], &update["to"]), (&json!("updating"), &json!("c15")));
    assert_eq!(previous, script(10));
    assert_eq!((&installed["previous"]["version_code"], &installed["pending"]["started"]), (&json!(10), &json!(false)));
    assert_eq!(landed, [10, 15]);
}

/// With a limit on the wait, the restart comes once it's passed, whatever's running, and not before; one only a head
/// asked for still waits.
#[test]
fn an_update_past_the_wait_limit_restarts_a_busy_host() {
    let host = Host::start(&[("BAUDE_UPDATE_WAIT_S", "4")]);
    let _busy = host.busy();
    host.ask(&json!({"op": "restart", "do": "free", "req": 1}));
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(host.landed(), [10], "a head's restart cut work short");
    host.offer(11);
    assert!(until(60, || host.installed()["version_code"] == 11));
    let put = Instant::now();
    assert!(until(60, || host.landed() == [10, 11]), "never restarted: {:?}", host.landed());
    assert!(put.elapsed() >= Duration::from_secs(3), "restarted after {:?}", put.elapsed());
}

/// An update just started, Force Restart pressed twice at once: still on it, and it's kept to be judged (one that dies
/// within its first minute is put back, and barred).
#[test]
fn an_update_restarted_by_hand_at_once_is_kept_and_one_that_dies_is_put_back() {
    let mut host = Host::start_as(&[], |folder| {
        let to = folder.join("baude-daemon");
        std::fs::copy(env!("CARGO_BIN_EXE_baude-daemon"), to).unwrap();
        executable(&folder.join("baude-daemon.previous"), &script(10));
        json!({"follows": "site", "version_code": 11, "version_name": "c11",
            "previous": {"version_code": 10, "version_name": "c10"},
            "pending": {"version_code": 11, "started": false}})
    });
    let said = |host: &Host| {
        let i = host.installed();
        json!([i["version_code"], i["pending"]["started"], i["rolled_back"]])
    };
    assert_eq!(said(&host), json!([11, true, null]));
    let mut after = vec![];
    for _ in 0..2 {
        host.force_restart();
        after.push(said(&host));
    }
    host.crash();
    let crashed = said(&host);
    println!("[version, started, barred] after each Force Restart: {after:?}; after a crash: {crashed}");
    assert_eq!(after, [json!([11, true, null]), json!([11, true, null])]);
    assert_eq!(crashed, json!([10, null, 11]));
    assert_eq!(host.landed(), [10]);
}

/// Restarted in place (the same process, so its children too) with a link's ssh and terminals up, over and over: what
/// the one before had started is collected as it ends (BaudeInternal#774).
#[test]
fn a_host_restarted_in_place_leaves_no_ended_programs_uncollected() {
    // (an ssh that stays up and says nothing)
    let ssh = tempfile::tempdir().unwrap();
    let ssh = ssh.path().join("ssh");
    executable(&ssh, "#!/bin/sh\nexec /bin/cat\n");
    let host = Host::start(&[("BAUDE_SSH", ssh.to_str().unwrap())]);
    let ended = || {
        let out = Command::new("ps").args(["-axo", "ppid=,stat="]).output().unwrap();
        let me = host.child.id().to_string();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        said.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|f| f[0] == me && f[1].starts_with('Z')).count()
    };
    host.ask(&json!({"op": "link", "where": {"via": "ssh", "dest": "far"}, "req": 1}));
    let mut left = vec![];
    for _ in 0..3 {
        let _busy = [host.busy(), host.busy()];
        std::thread::sleep(Duration::from_millis(500));
        host.force_restart();
        // (its own that have just ended are collected in a moment: none left at once is enough)
        let mut least = usize::MAX;
        until(10, || {
            least = least.min(ended());
            least == 0
        });
        left.push(least);
    }
    println!("ended and uncollected after each restart: {left:?}");
    assert_eq!(left, [0, 0, 0]);
}
