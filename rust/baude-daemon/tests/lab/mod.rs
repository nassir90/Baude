//! Real host processes on one machine, each a baude-daemon of its own state, socket and keys, linked by an ssh that goes
//! through the test, which slows the way, stalls it, cuts it or refuses it. (BAUDE_TEST_DAEMON: another build's binary,
//! to see how that one does; BAUDE_TEST_DAEMON_HOSTS: only for those of a test's hosts, a mesh being updated.)
#![allow(dead_code)] // (each test file uses its own part of it)

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

/// The way from one host to another: its bytes a second each way (0: as fast as they go), whether it's stalled (open,
/// and nothing gets through: what a network that's gone looks like), and its connections.
#[derive(Default)]
pub struct Way {
    pub rate: AtomicU64,
    pub stalled: AtomicBool,
    /// ssh can't get there at all: the file that says so.
    pub down: PathBuf,
    pub open: Mutex<Vec<UnixStream>>,
    pub made: AtomicU64,
    /// Its first connections this many carry nothing any more, and nobody's told.
    pub stranded: AtomicU64,
    /// When each of its two directions is next free to send.
    pub lanes: [Mutex<Option<Instant>>; 2],
    /// How long a byte takes to get there, in milliseconds.
    pub delay: AtomicU64,
    /// What's come through each direction, while it's watched.
    pub seen: Mutex<Option<[Vec<(Instant, Vec<u8>)>; 2]>>,
}

impl Way {
    /// Every connection on it dropped, as a network that's changed drops them.
    pub fn cut(&self) {
        for s in self.open.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    /// The network there gone, or back: what's open dropped, and ssh told there's no way.
    pub fn gone(&self, gone: bool) {
        if gone {
            fs::write(&self.down, "").unwrap();
            self.cut();
        } else {
            fs::remove_file(&self.down).unwrap();
        }
    }

    /// The network its connections were on gone from under them: they look alive, and new ones are made.
    pub fn strand(&self) {
        self.stranded.store(self.made.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    pub fn carry(self: &Arc<Self>, made: u64, lane: usize, mut from: UnixStream, mut to: UnixStream) {
        let way = self.clone();
        // (what's on its way, each piece with when it's there: a window's worth at most, as TCP's)
        let (sent, coming) = mpsc::sync_channel::<(Instant, Vec<u8>)>(64);
        let mut back = from.try_clone().unwrap();
        thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                while way.stalled.load(Ordering::Relaxed) || made < way.stranded.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(50));
                }
                let rate = way.rate.load(Ordering::Relaxed);
                let gone = if rate > 0 {
                    // (all its connections share it)
                    let mut free = way.lanes[lane].lock().unwrap();
                    let gone = free.unwrap_or_else(Instant::now).max(Instant::now()) + Duration::from_secs_f64(n as f64 / rate as f64);
                    *free = Some(gone);
                    thread::sleep(gone.saturating_duration_since(Instant::now()));
                    gone
                } else {
                    Instant::now()
                };
                let there = gone + Duration::from_millis(way.delay.load(Ordering::Relaxed));
                if sent.send((there, buf[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
        let way = self.clone();
        thread::spawn(move || {
            for (there, bytes) in coming {
                thread::sleep(there.saturating_duration_since(Instant::now()));
                if let Some(seen) = way.seen.lock().unwrap().as_mut() {
                    seen[lane].push((Instant::now(), bytes.clone()));
                }
                if to.write_all(&bytes).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(Shutdown::Both);
            let _ = back.shutdown(Shutdown::Both);
            let _ = back.flush();
        });
    }

    /// What comes through noted from now on.
    pub fn watch(&self) {
        *self.seen.lock().unwrap() = Some(Default::default());
    }

    /// What's come through each way since watched, each piece with when.
    pub fn watched(&self) -> [Vec<(Instant, Vec<u8>)>; 2] {
        self.seen.lock().unwrap().take().unwrap_or_default()
    }
}

pub struct Lab {
    pub dir: tempfile::TempDir,
    pub hosts: Mutex<HashMap<String, Child>>,
    pub ways: Mutex<HashMap<(String, String), Arc<Way>>>,
}

impl Lab {
    pub fn new() -> Lab {
        // (a short path: a socket's has to fit in 104 bytes)
        let dir = tempfile::Builder::new().prefix("bm").tempdir_in("/tmp").unwrap();
        Lab { dir, hosts: Mutex::default(), ways: Mutex::default() }
    }

    pub fn home(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn socket(&self, name: &str) -> PathBuf {
        self.home(name).join("run/host.sock")
    }

    /// A host started. direct: it takes links straight from other members (at 127.0.0.1, for a Tailscale address).
    pub fn host(&self, name: &str, direct: bool) {
        let home = self.home(name);
        for d in ["run", "ways"] {
            fs::create_dir_all(home.join(d)).unwrap();
            fs::set_permissions(home.join(d), fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(home.join("network"), "192.0.2.1\n").unwrap();
        let ssh = home.join("ssh");
        // (ssh as far as the mesh can tell: `ssh … -- NAME baude-headless connect`)
        fs::write(
            &ssh,
            format!(
                "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nway='{}'/\"$2\"\n[ -e \"$way/down\" ] && {{ echo \"ssh: connect to host $2 port 22: Network is unreachable\" >&2; exit 255; }}\n[ -e \"$way/slow\" ] && sleep $(cat \"$way/slow\")\n[ -S \"$way/host.sock\" ] || {{ echo \"ssh: connect to host $2 port 22: Connection refused\" >&2; exit 255; }}\nBAUDE_RUNTIME_DIR=\"$way\" exec '{}' connect\n",
                home.join("ways").display(),
                env!("CARGO_BIN_EXE_baude-daemon"),
            ),
        )
        .unwrap();
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
        let log = fs::OpenOptions::new().append(true).create(true).open(home.join("log")).unwrap();
        let old = std::env::var("BAUDE_TEST_DAEMON").ok().filter(|_| {
            std::env::var("BAUDE_TEST_DAEMON_HOSTS").map_or(true, |hosts| hosts.split(',').any(|h| h == name))
        });
        let mut cmd = Command::new(old.unwrap_or_else(|| env!("CARGO_BIN_EXE_baude-daemon").into()));
        cmd.args(["serve", "--mesh", "--name", name, "--group", "test", "--state"])
            .arg(home.join("state"))
            .arg("--socket")
            .arg(self.socket(name))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state-home"))
            .env("BAUDE_RUNTIME_DIR", home.join("run"))
            .env("BAUDE_SSH", &ssh)
            .env("BAUDE_NETWORK_FILE", home.join("network"))
            .env("BAUDE_MESH_ADDRESS", if direct { "127.0.0.1" } else { "off" })
            .stdout(Stdio::piped())
            .stderr(log);
        // (a stand-in for Claude Code, if the test put one there)
        if home.join("claude").exists() {
            cmd.env("BAUDE_CLAUDE", home.join("claude"));
        }
        let mut child = cmd.spawn().unwrap();
        let mut banner = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut banner).unwrap();
        assert!(banner.contains("socket"), "{name} didn't start: {banner}");
        if let Some(mut was) = self.hosts.lock().unwrap().insert(name.into(), child) {
            let _ = was.kill();
        }
    }

    pub fn kill(&self, name: &str) {
        let mut child = self.hosts.lock().unwrap().remove(name).unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        let _ = fs::remove_file(self.socket(name));
    }

    /// ssh gets from one host to another, by this way.
    pub fn way(&self, from: &str, to: &str) -> Arc<Way> {
        let at = self.home(from).join("ways").join(to);
        fs::create_dir(&at).unwrap();
        fs::set_permissions(&at, fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(at.join("host.sock")).unwrap();
        let way = Arc::new(Way { down: at.join("down"), ..Way::default() });
        let (carrier, target) = (way.clone(), self.socket(to));
        thread::spawn(move || {
            for near in listener.incoming() {
                let Ok(near) = near else { return };
                let Ok(far) = UnixStream::connect(&target) else { continue };
                let made = carrier.made.fetch_add(1, Ordering::Relaxed);
                carrier.open.lock().unwrap().extend([near.try_clone().unwrap(), far.try_clone().unwrap()]);
                carrier.carry(made, 0, near.try_clone().unwrap(), far.try_clone().unwrap());
                carrier.carry(made, 1, far, near);
            }
        });
        self.ways.lock().unwrap().insert((from.into(), to.into()), way.clone());
        way
    }

    /// from links to to by ssh, and is.
    pub fn link(&self, from: &str, to: &str) -> Arc<Way> {
        let way = self.way(from, to);
        let got = self.ask(from, None, &json!({"op": "link", "where": {"via": "ssh", "dest": to}, "req": 1})).unwrap();
        assert_eq!(got["op"], "linking", "{got}");
        self.until(20, &format!("{from} linked to {to}"), || self.hops(from, to) == Some(1));
        way
    }

    pub fn id(&self, name: &str) -> String {
        self.ask(name, None, &json!({"op": "hello", "client": "tool", "version": 57, "req": 1})).unwrap()["server"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// What a member may do on a host set, as its own user sets it.
    pub fn lets(&self, on: &str, member: &str, level: &str) {
        let set = json!({"op": "access_set", "who": format!("machine:{}", self.id(member)), "level": level, "req": 5});
        let got = self.ask(on, None, &set).unwrap();
        assert_ne!(got["op"], "error", "{got}");
    }

    pub fn mesh(&self, name: &str) -> Value {
        self.ask(name, None, &json!({"op": "hello", "client": "tool", "version": 57, "req": 1})).unwrap()["server"]["mesh"].take()
    }

    /// How many links from one to another, by its own list of who's reached.
    pub fn hops(&self, from: &str, to: &str) -> Option<i64> {
        let mesh = self.mesh(from);
        mesh["members"].as_array()?.iter().find(|m| m["name"] == to)?["hops"].as_i64()
    }

    /// The answer to a request of name's host, or of member through it.
    pub fn ask(&self, name: &str, member: Option<&str>, msg: &Value) -> Result<Value, String> {
        self.ask_within(name, member, msg, Duration::from_secs(60))
    }

    pub fn ask_within(&self, name: &str, member: Option<&str>, msg: &Value, limit: Duration) -> Result<Value, String> {
        let mut out = UnixStream::connect(self.socket(name)).map_err(|e| e.to_string())?;
        out.set_read_timeout(Some(limit)).unwrap();
        let mut lines = BufReader::new(out.try_clone().unwrap());
        let mut say = |msg: &Value| writeln!(out, "{msg}").map_err(|e| e.to_string());
        // (its answer, by its number: what else the host says meanwhile isn't)
        let mut answer = |req: &Value| loop {
            let mut line = String::new();
            if lines.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Err("the connection closed".to_owned());
            }
            let got: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
            if got["op"] != "ping" && (req.is_null() || got["req"] == *req) {
                return Ok(got);
            }
        };
        if let Some(member) = member {
            say(&json!({"op": "relay", "to": member, "req": 0}))?;
            let got = answer(&json!(0))?;
            if got["op"] != "relayed" {
                return Err(got["error"].to_string());
            }
        }
        say(msg)?;
        // (it says it's there while it waits, as every client does)
        let done = AtomicBool::new(false);
        thread::scope(|s| {
            s.spawn(|| {
                let mut since = Instant::now();
                while !done.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(5));
                    if since.elapsed() > Duration::from_secs(5) {
                        since = Instant::now();
                        let _ = say(&json!({"op": "ping"}));
                    }
                }
            });
            let got = answer(&msg["req"]);
            done.store(true, Ordering::Relaxed);
            got
        })
    }

    /// A short request of member, through name's host: how long it took.
    pub fn hello(&self, name: &str, member: &str) -> Result<Duration, String> {
        let began = Instant::now();
        let got = self.ask(name, Some(member), &json!({"op": "hello", "client": "tool", "version": 57, "req": 1}))?;
        if got["server"]["id"] == member { Ok(began.elapsed()) } else { Err(got.to_string()) }
    }

    pub fn until(&self, seconds: u64, what: &str, done: impl Fn() -> bool) -> Duration {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(seconds), "not {what} in {seconds} s\n{}", self.logs());
            thread::sleep(Duration::from_millis(100));
        }
        began.elapsed()
    }

    /// What a host says of the links it makes.
    pub fn links(&self, name: &str) -> String {
        let got = self.ask_within(name, None, &json!({"op": "hello", "client": "tool", "version": 57, "req": 1}), Duration::from_secs(2));
        got.map_or_else(|e| e, |got| format!("{}{}", got["server"]["mesh"]["links"], got["server"]["mesh"]["found"]))
    }

    pub fn logs(&self) -> String {
        let read = |p: &Path| fs::read_to_string(p).unwrap_or_default();
        self.hosts.lock().unwrap().keys().map(|n| format!("--- {n}\n{}{}\n", read(&self.home(n).join("log")), self.links(n))).collect()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        for child in self.hosts.lock().unwrap().values_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
