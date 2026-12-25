//! (the chat's host) What runs a model of another host's for a chat here (agent/<member>/<its value>)
//! is run there (agentproxy.rs's Run, on its host), reached through the mesh
//! by this host's own socket, its tools (this host's tool servers, and the host tools: Read, Write, … in the chat's
//! folder) run here and carried to it; what it says sent on as claude's stream-json is. pi's session of the chat
//! lives here (PiSession): a copy carried there for pi to take it up, what pi adds sent back and kept.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use base64::Engine;
use baude_wire::types as wire;
use baude_wire::{LineReader, constants, write_line};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, watch},
    task::spawn_blocking,
    time::{Instant, sleep_until, timeout},
};

use crate::filelines::FileLines;
use crate::{
    agent::{Agent, Event, Input},
    state::{GRACE_S, Session, home, text},
    wording::{say, say_with},
};

/// The flags of a caller's run that say what it is.
const HOST_TOOL: &str = "mcp__host__";
/// Bytes of pi's session carried with an agent, at most.
const SESSIONS_MAX: u64 = 64 << 20;
/// A proxied run's number, in place of a process id (it has none here): what its events are known by.
static NUMBERS: AtomicU32 = AtomicU32::new(0x8000_0000);

/// What's said to the far host's agent run, on its link: the agent's relays, its input, its end, the link's pings.
#[derive(serde::Serialize)]
#[serde(untagged)]
enum ToMesh {
    Mcp(wire::Mcp),
    McpClose(wire::McpClose),
    In(wire::In),
    Close(wire::Close),
    Kill(wire::Kill),
    Ping(wire::Ping),
}

/// What a proxied run is started with, taken under the lock.
pub(crate) struct Start {
    sid: String,
    member: String,
    cwd: PathBuf,
    env: HashMap<String, String>,
    servers: BTreeMap<String, crate::codex::McpServerSpec>,
    host_tools: Vec<String>,
    ask_for: wire::Agent,
    pi: Option<String>,
    socket: PathBuf,
    calls_tools: bool,
}

/// A proxied run of session's model (agent/<member>/<inner>), with what a chat's told (told) and its tool servers
/// (tools), from the host whose socket is socket.
pub(crate) fn start(
    server: &crate::server::Server,
    session: &Session,
    told: Option<String>,
    tools: Option<crate::agenttools::Tools>,
) -> Option<Start> {
    let (member, inner) = crate::models::proxied(session.meta.model.as_deref())?;
    let program = crate::models::model_program(Some(inner.as_str()));
    let cwd = Some(session.meta.cwd.as_str()).filter(|c| !c.is_empty())
        .map(PathBuf::from)
        .filter(|c| c.is_dir())
        .unwrap_or_else(home);
    let mut servers: BTreeMap<String, crate::codex::McpServerSpec> = tools
        .as_ref()
        .map(|t| &t.servers)
        .into_iter()
        .flatten()
        .filter(|(n, s)| {
            s.command.as_deref().is_some_and(|c| !c.is_empty())
                && crate::state::is_id(n)
                && n.as_str() != crate::tools::host::NAME
        })
        .map(|(n, s)| (n.clone(), s.clone()))
        .collect();
    // (Meta only reads there too)
    let reads = session.meta.local_meta().then(|| crate::agenttools::READS.map(str::to_owned));
    let host_tools = crate::tools::host::wanted(reads.as_ref().map(|r| r.as_slice()));
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("baude-daemon"));
    let host_server = crate::codex::McpServerSpec {
            command: Some(exe.to_string_lossy().into_owned()),
            args: Some(vec![
                "tools".into(),
                "--cwd".into(),
                cwd.to_string_lossy().into_owned(),
                "--only".into(),
                host_tools.join(","),
            ]),
            ..Default::default()
        };
    // (Apple's window is too small for them beside Meta's own: as here, it has the app's alone)
    if !(program == "apple" && session.meta.local_meta()) {
        servers.insert(crate::tools::host::NAME.into(), host_server);
    }
    let sid = session.meta.cli_id.as_deref().filter(|s| !s.is_empty())
        .unwrap_or(session.session_id())
        .to_owned();
    let effort = session.meta.effort.clone().filter(|e| program == "pi" && !e.is_empty());
    let told = told.filter(|_| crate::sessions::program(session.meta.model.as_deref()) == "pi");
    let ask_for = wire::Agent {
        req: Some(Some(1.into())),
        model: Some(inner.clone()),
        mode: Some(Some("default".into())),
        effort: Some(effort),
        resume: Some(Some(sid.clone())),
        system_prompt: Some(session.meta.options.system.clone().filter(|_| session.meta.local_meta())),
        persist: Some(true),
        append_system_prompt: Some(told),
        servers: Some(servers.keys().cloned().collect()),
        cwd: Some(cwd.to_string_lossy().into_owned()),
        ..Default::default()
    };
    // (does its model call tools, as its host says: one that doesn't only talks, its program starting no servers)
    let view = server.mesh.view(server);
    let calls_tools = view
        .members
        .iter()
        .flatten()
        .filter(|m| m.id == member)
        .flat_map(|m| m.providers.iter().flatten())
        .filter(|p| p.http != Some(true))
        .flat_map(|p| p.models.iter().flatten())
        .find(|m| m.value == inner)
        .is_none_or(|m| m.tools != Some(false));
    let mut env: HashMap<String, String> = std::env::vars().collect();
    env.extend(session.environment.clone());
    Some(Start {
        sid: session.session_id().to_owned(),
        pi: (program == "pi").then(|| sid.clone()),
        member,
        cwd,
        env,
        servers,
        host_tools,
        ask_for,
        socket: server.setup.socket.clone(),
        calls_tools,
    })
}

/// What the program says, its tools on the chat's host named as they'd be if they ran here (mcp__host__Read: Read).
fn bare(msg: Value) -> Value {
    let strip = |v: Value| match v {
        Value::String(s) if s.starts_with(HOST_TOOL) => json!(s[HOST_TOOL.len()..]),
        v => bare(v),
    };
    match msg {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| {
                    let v = if matches!(k.as_str(), "name" | "tool_name") {
                        strip(v)
                    } else {
                        bare(v)
                    };
                    (k, v)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(strip).collect()),
        v => v,
    }
}

// ---- pi's session, kept here

fn line(entry: &Value) -> String {
    serde_json::to_string(entry).unwrap_or_default()
}

/// A pi session file's first line, if it's a session's header.
fn head(path: &Path) -> Option<Value> {
    let mut lines = FileLines::open(path, 0).ok()?;
    let first = String::from_utf8_lossy(lines.next().unwrap_or_default());
    let head: Value = serde_json::from_str(if first.trim().is_empty() {
        "{}"
    } else {
        &first
    })
    .ok()?;
    (head["type"] == "session").then_some(head)
}

/// A chat's pi session: one for each session, whatever runs it. Its owner is the run whose
/// notices it takes, with what tells a run after it that it's ended (its end handled: what it said, all taken). Its
/// file's only read and written on a blocking thread.
struct Pi {
    owner: Mutex<Option<(u32, watch::Receiver<()>)>>,
    file: Mutex<PiSession>,
}

impl Pi {
    fn owner(&self) -> Option<u32> {
        self.owner.lock().unwrap().as_ref().map(|(run, _)| *run)
    }
}

/// A chat's pi session file, kept as pi run on another host adds to it.
struct PiSession {
    root: PathBuf,
    sid: String,
    cwd: PathBuf,
    path: Option<PathBuf>,
    lines: Vec<String>,
    // (its file's header's timestamp, as pi wrote it: only compared, to see the file was begun again)
    stamp: Value,
    whole: bool,
}

/// Each chat's pi session, by (pi's sessions folder, its id).
type PiSessions = HashMap<(PathBuf, String), Arc<Pi>>;

static PI_SESSIONS: LazyLock<Mutex<PiSessions>> = LazyLock::new(Default::default);

fn pi_root() -> PathBuf {
    crate::models::pi_dir().join("sessions")
}

/// (pi run here, on this machine, as it's started) No run elsewhere writes to a session's file from now on.
pub(crate) fn release(sid: &str) {
    if let Some(pi) = PI_SESSIONS
        .lock()
        .unwrap()
        .get(&(pi_root(), sid.to_owned()))
    {
        *pi.owner.lock().unwrap() = None;
    }
}

impl PiSession {
    /// Its file as it is now: the one pi here would take up (the first by name that's its id's and the chat's
    /// folder's), else the newest of its id's.
    fn load(&mut self) {
        (self.path, self.lines, self.stamp, self.whole) = (None, vec![], Value::Null, false);
        let Ok(dir) = fs::read_dir(&self.root) else {
            return;
        };
        let mut names: Vec<String> = dir
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(&self.sid) && n.ends_with(".jsonl"))
            .collect();
        names.sort(); // (os.listdir's order isn't one; the first by name, as pi's findById reads them)
        let here = fs::canonicalize(&self.cwd).ok();
        let heads: Vec<(String, Value)> = names
            .into_iter()
            .filter_map(|n| head(&self.root.join(&n)).map(|h| (n, h)))
            .filter(|(_, h)| h["id"] == self.sid.as_str())
            .collect();
        let when = |n: &str| {
            fs::metadata(self.root.join(n))
                .and_then(|m| m.modified())
                .ok()
        };
        let found = heads
            .iter()
            .find(|(_, h)| {
                here.is_some()
                    && fs::canonicalize(h["cwd"].as_str().unwrap_or_default()).ok() == here
            })
            .map(|(n, _)| n.clone())
            .or_else(|| {
                heads
                    .iter()
                    .max_by_key(|(n, _)| when(n))
                    .map(|(n, _)| n.clone())
            });
        let Some(found) = found else {
            return;
        };
        let path = self.root.join(&found);
        let Ok(bytes) = fs::read(&path) else {
            return;
        };
        let text = String::from_utf8_lossy(&bytes);
        self.lines = text
            .lines()
            .skip(1)
            .filter(|r| !r.trim().is_empty())
            .map(str::to_owned)
            .collect();
        self.stamp = head(&path)
            .map(|h| h["timestamp"].clone())
            .unwrap_or_default();
        self.path = Some(path);
    }

    /// A notice of a run's (owned: the run's its owner now): false if it's of no use (not its owner's, another
    /// session's, entries missing before it, or not written). One that starts the session again is written beside
    /// it, not over it.
    fn take(&mut self, said: &Value, owned: bool) -> bool {
        let (header, start, entries) = (&said["header"], &said["from"], &said["entries"]);
        let Some(start) = start.as_u64().map(|s| s as usize) else {
            return false;
        };
        let Some(entries) = entries.as_array() else {
            return false;
        };
        if !owned
            || !header.is_object()
            || header["id"] != self.sid.as_str()
            || start > self.lines.len()
        {
            return false;
        }
        if start == 0 && self.path.is_some() && header["timestamp"] != self.stamp {
            (self.path, self.lines) = (None, vec![]); // (a session begun again there: the one here kept as it is)
        }
        let new: Vec<String> = entries.iter().filter(|e| e.is_object()).map(line).collect();
        let appending = self.path.is_some() && start == self.lines.len() && !self.whole;
        let mut lines = self.lines[..start].to_vec();
        lines.extend(new.iter().cloned());
        if self.path.is_none() {
            let when = header["timestamp"]
                .as_str()
                .map(|t| t.replace([':', '.'], "-"))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "session".into());
            self.path = Some(self.root.join(format!("{when}_{}.jsonl", self.sid)));
            self.stamp = header["timestamp"].clone();
        }
        let path = self.path.clone().unwrap();
        let wrote = (|| -> std::io::Result<()> {
            fs::create_dir_all(&self.root)?;
            if appending {
                let mut f = fs::OpenOptions::new().append(true).open(&path)?;
                std::io::Write::write_all(
                    &mut f,
                    new.iter()
                        .map(|n| format!("{n}\n"))
                        .collect::<String>()
                        .as_bytes(),
                )?;
            } else {
                let mut head = header.clone();
                head["cwd"] = json!(self.cwd);
                let part = PathBuf::from(format!("{}.part", path.display()));
                let body: String = std::iter::once(line(&head))
                    .chain(lines.iter().cloned())
                    .map(|n| n + "\n")
                    .collect();
                fs::write(&part, body)?;
                fs::rename(&part, &path)?;
            }
            Ok(())
        })();
        if wrote.is_err() {
            (self.lines, self.whole) = (lines, true); // (what it has, written whole next time)
            return false;
        }
        (self.lines, self.whole) = (lines, false);
        true
    }
}

/// A session's files under root (names with one of ids in them), {path in root: base64}; None if they're more than
/// SESSIONS_MAX bytes.
fn pack(root: &Path, ids: &[String]) -> Option<serde_json::Map<String, Value>> {
    let mut out = serde_json::Map::new();
    let mut size = 0u64;
    let Ok(dir) = fs::read_dir(root) else {
        return Some(out);
    };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !ids.iter().any(|i| name.contains(i.as_str())) {
            continue;
        }
        let top = root.join(&name);
        let mut files = vec![];
        if top.is_file() {
            files.push(top);
        } else {
            let mut stack = vec![top];
            while let Some(d) = stack.pop() {
                if d.is_symlink() {
                    continue;
                }
                for e in fs::read_dir(&d).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() && !p.is_symlink() {
                        stack.push(p);
                    } else {
                        files.push(p);
                    }
                }
            }
        }
        for path in files {
            if !path.is_file() || path.is_symlink() {
                continue;
            }
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            size += meta.len();
            if size > SESSIONS_MAX {
                return None;
            }
            if let Ok(bytes) = fs::read(&path) {
                out.insert(
                    rel.display().to_string(),
                    json!(base64::engine::general_purpose::STANDARD.encode(bytes)),
                );
            }
        }
    }
    Some(out)
}

// ---- the run

/// A proxied run started: its events sent as an agent's are, known by a number of its own (it has no process here).
pub(crate) fn spawn(start: Start, events: mpsc::UnboundedSender<Event>) -> Agent {
    let key = NUMBERS.fetch_add(1, Ordering::Relaxed);
    let (input, commands) = mpsc::unbounded_channel();
    // (initialize: its first)
    let _ = input.send(Input::Message(
        json!({"type": "control_request", "request_id": "baude_1",
        "request": {"subtype": "initialize", "hooks": null}}),
    ));
    tokio::spawn(run(start, key, events, commands));
    Agent::proxied(key, input)
}

struct Run {
    start: Start,
    key: u32,
    events: mpsc::UnboundedSender<Event>,
    opened: BTreeSet<String>,
    checked: bool,
    relays: HashMap<i64, mpsc::UnboundedSender<Option<String>>>,
    to_mesh: Vec<ToMesh>,
    /// (pi's session's owner) Dropped at its end: a run of the session's after it told.
    done: Option<watch::Sender<()>>,
}

impl Run {
    fn emit(&self, msg: Value) {
        let _ = self
            .events
            .send(Event::Message(self.start.sid.clone(), self.key, msg));
    }

    /// A note in the chat; warn: one shown over its reply too.
    fn say(&self, text: String, warn: bool) {
        let mut m = json!({"type": "_stderr", "text": text});
        if warn {
            m["warn"] = json!(true);
        }
        self.emit(m);
    }

    /// Once, as the model first says anything: the chat told if any of its MCP servers never reached the program on
    /// host, as the model would otherwise make up what they'd have said.
    fn check(&mut self, host: &str) {
        if std::mem::replace(&mut self.checked, true) {
            return;
        }
        let missing: Vec<&String> = self
            .start
            .servers
            .keys()
            .filter(|n| !self.opened.contains(*n))
            .collect();
        if missing.is_empty() || !self.start.calls_tools {
            return;
        }
        let which: Vec<String> = missing
            .iter()
            .map(|n| {
                if n.as_str() == crate::tools::host::NAME {
                    say_with(
                        "agent_proxy.chat_tools",
                        &[("names", (self.start.host_tools.join(", ")).into())],
                    )
                } else {
                    let mut c = n.chars();
                    let name = c.next().map_or(String::new(), |f| {
                        f.to_uppercase().collect::<String>() + c.as_str()
                    });
                    say_with("agent_proxy.server_tools", &[("name", name.into())])
                }
            })
            .collect();
        let said = which.join(" and ");
        let mut c = said.chars();
        let tools = c.next().map_or(String::new(), |f| {
            f.to_uppercase().collect::<String>() + c.as_str()
        });
        self.say(
            say_with(
                "agent_proxy.tools_missing",
                &[("tools", tools.into()), ("host", host.into())],
            ),
            true,
        );
    }

    /// One of its MCP servers started here for it (conn: its number there), its lines carried both ways.
    fn open(
        &mut self,
        conn: &Value,
        name: &Value,
        back: &mpsc::UnboundedSender<(i64, Option<String>)>,
    ) {
        let (Some(conn), Some(server)) = (
            conn.as_i64(),
            name.as_str()
                .and_then(|n| self.start.servers.get(n))
                .cloned(),
        ) else {
            self.to_mesh.push(ToMesh::McpClose(wire::McpClose { conn: conn.as_i64().map(Into::into), ..Default::default() }));
            return;
        };
        let name = name.as_str().unwrap().to_owned();
        let command = server.command.clone().unwrap_or_default();
        let args = server.args.clone().unwrap_or_default();
        let mut cmd = Command::new(&command);
        cmd.args(&args)
            .current_dir(&self.start.cwd)
            .env_clear()
            .envs(&self.start.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        cmd.envs(server.env.iter().flatten());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.say(
                    say_with(
                        "agent_proxy.tools_not_started",
                        &[
                            ("name", name.into()),
                            (
                                "why",
                                (crate::state::os_text(&e, Some(Path::new(&command)))).into(),
                            ),
                        ],
                    ),
                    false,
                );
                self.to_mesh.push(ToMesh::McpClose(wire::McpClose { conn: Some(conn.into()), ..Default::default() }));
                return;
            }
        };
        self.opened.insert(name);
        let (tx, mut lines) = mpsc::unbounded_channel::<Option<String>>();
        self.relays.insert(conn, tx);
        let mut stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        let back = back.clone();
        tokio::spawn(async move {
            let mut closing = None;
            loop {
                tokio::select! {
                    line = stdout.next_line() => match line {
                        Ok(Some(line)) => {
                            if !line.trim().is_empty() {
                                let _ = back.send((conn, Some(line)));
                            }
                        }
                        _ => break,
                    },
                    got = lines.recv(), if stdin.is_some() => match got {
                        Some(Some(line)) => {
                            let w = stdin.as_mut().unwrap();
                            if w.write_all(format!("{line}\n").as_bytes()).await.is_err() || w.flush().await.is_err() {
                                stdin = None;
                                let _ = back.send((conn, None));
                            }
                        }
                        _ => {
                            stdin = None; // (closed: given 2 s to go, then killed)
                            closing = Some(Instant::now() + Duration::from_secs(2));
                        }
                    },
                    _ = async { sleep_until(closing.unwrap()).await }, if closing.is_some() => {
                        let _ = child.start_kill();
                        closing = None;
                    }
                }
            }
            let _ = back.send((conn, None)); // (its end: closed there if it's still open)
            if let Some(at) = closing {
                let _ = timeout(at.saturating_duration_since(Instant::now()), child.wait()).await;
                let _ = child.start_kill();
            }
        });
    }

    fn close(&mut self, conn: i64) {
        if let Some(tx) = self.relays.remove(&conn) {
            let _ = tx.send(None);
        }
    }
}

/// The next message that isn't a ping, if one comes within wait.
pub(crate) async fn next_frame<R: tokio::io::AsyncRead + Unpin>(
    r: &mut LineReader<BufReader<R>>,
    wait: Duration,
) -> Option<Value> {
    timeout(wait, async {
        while let Ok(Some(f)) = r.read().await {
            if f["op"] != "ping" {
                return Some(f);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

/// A channel through this host's own socket to member, past relay and hello: (reader, writer, its info).
pub(crate) async fn reach(
    socket: &Path,
    member: &str,
) -> Result<
    (
        LineReader<BufReader<crate::platform::LocalClientRead>>,
        crate::platform::LocalClientWrite,
        Value,
    ),
    String,
> {
    crate::state::own_socket(socket).map_err(|e| e.to_string())?;
    let stream = crate::platform::connect_local(socket)
        .await
        .map_err(|e| crate::state::os_text(&e, None))?;
    let (r, mut w) = crate::platform::split_client(stream);
    let mut r = LineReader::new(BufReader::new(r));
    let said = |reply: &Value| crate::tools::client::said(reply);
    write_line(&mut w, &json!({"op": "relay", "to": member, "req": 0}))
        .await
        .map_err(|e| e.to_string())?;
    let reply = next_frame(&mut r, Duration::from_secs(constants::OPEN_S as u64 + 5)).await;
    if reply.as_ref().is_none_or(|r| r["op"] != "relayed") {
        let s = reply.as_ref().map(said).unwrap_or_default();
        return Err(if s.is_empty() {
            "the host process here didn't answer".into()
        } else {
            s
        });
    }
    write_line(
        &mut w,
        &json!({"op": "hello", "client": "tool", "version": constants::VERSION}),
    )
    .await
    .map_err(|e| e.to_string())?;
    let reply = next_frame(&mut r, crate::tools::client::HELLO).await;
    let silent = reply.is_none();
    let Some(reply) = reply.filter(|r| r["op"] == "hello") else {
        return Err(if silent { format!("{member} didn't answer") } else { format!("{member} isn't a Baude host") });
    };
    let info = if reply["server"].is_object() {
        reply["server"].clone()
    } else {
        json!({})
    };
    Ok((r, w, info))
}

async fn run(
    start: Start,
    key: u32,
    events: mpsc::UnboundedSender<Event>,
    mut commands: mpsc::UnboundedReceiver<Input>,
) {
    let mut me = Run {
        start,
        key,
        events,
        opened: BTreeSet::new(),
        checked: false,
        relays: HashMap::new(),
        to_mesh: vec![],
        done: None,
    };
    let member = me.start.member.clone();
    let short: String = member.chars().take(8).collect();
    // (pi's session: a run of this session's before it, its last notices taken first; then the file pi takes up)
    if let Some(sid) = me.start.pi.clone() {
        let pi = PI_SESSIONS
            .lock()
            .unwrap()
            .entry((pi_root(), sid.clone()))
            .or_insert_with(|| {
                Arc::new(Pi {
                    owner: Mutex::new(None),
                    file: Mutex::new(PiSession {
                        root: pi_root(),
                        sid: sid.clone(),
                        cwd: me.start.cwd.clone(),
                        path: None,
                        lines: vec![],
                        stamp: Value::Null,
                        whole: false,
                    }),
                })
            })
            .clone();
        let before = pi.owner.lock().unwrap().clone();
        if let Some((_, mut ended)) = before.filter(|(b, _)| *b != key) {
            let _ = timeout(Duration::from_secs(6), ended.changed()).await;
        }
        let (done, ended) = watch::channel(());
        me.done = Some(done);
        *pi.owner.lock().unwrap() = Some((key, ended));
        let cwd = me.start.cwd.clone();
        let shipped = spawn_blocking(move || {
            let path = {
                let mut file = pi.file.lock().unwrap();
                file.cwd = cwd;
                file.load();
                file.path.clone()
            };
            let shipped = match &path {
                Some(p) => pack(
                    &pi_root(),
                    &[p.file_name().unwrap().to_string_lossy().into_owned()],
                ),
                None => Some(serde_json::Map::new()),
            };
            shipped.filter(|s| path.is_none() || !s.is_empty())
        })
        .await
        .unwrap_or_else(|e| {
            eprintln!("proxied: pi's session {sid} couldn't be read: {e}");
            None
        });
        match shipped {
            Some(s) => me.start.ask_for.sessions = Some(s.into_iter().collect()),
            None => {
                me.say(say("agent_proxy.pi_too_big", &[]), false);
                return end(&mut me, Some(1), None).await;
            }
        }
    }
    // (reached, and asked to run it there; what's said to it meanwhile kept, in its order)
    let mut waiting = vec![];
    let reached = {
        let reaching = reach(&me.start.socket, &member);
        tokio::pin!(reaching);
        loop {
            tokio::select! {
                got = &mut reaching => break Some(got),
                cmd = commands.recv() => match cmd {
                    Some(Input::Message(v)) => waiting.push(json!({"op": "in", "line": crate::text::json_str(&v)})),
                    Some(Input::Stop(true)) => waiting.push(json!({"op": "close"})),
                    // (given up on, or killed, as it was being reached: gone, and what's started there stopped
                    // with the connection)
                    _ => break None,
                },
            }
        }
    };
    let Some(reached) = reached else {
        return end(&mut me, Some(-1), None).await;
    };
    let (mut r, mut w, info) = match reached {
        Ok(got) => got,
        Err(why) => {
            me.say(
                say_with(
                    "agent_proxy.unreachable",
                    &[("host", short.into()), ("why", why.into())],
                ),
                false,
            );
            return end(&mut me, Some(1), None).await;
        }
    };
    let host = text(&info["name"]).map_or_else(|| short.clone(), str::to_owned);
    let _ = write_line(&mut w, &me.start.ask_for).await;
    // (its answer waited for; stopped, killed or deleted meanwhile: gone at once, and stopped there if it's started)
    let until = Instant::now() + Duration::from_secs(constants::OPEN_S as u64 + 60);
    let reply = {
        let answer = next_frame(&mut r, until.saturating_duration_since(Instant::now()));
        tokio::pin!(answer);
        loop {
            tokio::select! {
                got = &mut answer => break Some(got),
                cmd = commands.recv() => match cmd {
                    Some(Input::Message(v)) => waiting.push(json!({"op": "in", "line": crate::text::json_str(&v)})),
                    Some(Input::Stop(true)) => waiting.push(json!({"op": "close"})),
                    _ => break None,
                },
            }
        }
    };
    let Some(reply) = reply else {
        // (pi's session kept as this run's till it's stopped there, if it starts: a run after it waits for that)
        let done = me.done.take();
        tokio::spawn(async move {
            let reply = next_frame(&mut r, until.saturating_duration_since(Instant::now())).await;
            if reply.is_some_and(|f| f["op"] == "agent_started") {
                let _ = write_line(&mut w, &json!({"op": "kill"})).await;
            }
            let _ = w.shutdown().await;
            drop(done);
        });
        return end(&mut me, Some(-1), None).await;
    };
    if reply.as_ref().is_none_or(|r| r["op"] != "agent_started") {
        let s = reply
            .as_ref()
            .map(crate::tools::client::said)
            .unwrap_or_default();
        let why = if s.is_empty() {
            say("agent_proxy.no_answer", &[])
        } else {
            s
        };
        me.say(
            say_with(
                "agent_proxy.didnt_run",
                &[("host", host.into()), ("why", why.into())],
            ),
            false,
        );
        return end(&mut me, Some(1), None).await;
    }
    // (a stop while it was started: its grace from now, as a stop's after)
    let stopped = waiting.iter().any(|m| m["op"] == "close");
    for msg in waiting {
        let _ = write_line(&mut w, &msg).await;
    }
    let (back, mut backs) = mpsc::unbounded_channel::<(i64, Option<String>)>();
    let mut ping = tokio::time::interval(Duration::from_secs(constants::PING_S as u64));
    ping.tick().await;
    // (when it's killed (true), or given up on (false))
    let mut deadline: Option<(Instant, bool)> =
        stopped.then(|| (Instant::now() + Duration::from_secs(GRACE_S), true));
    let code: Option<i32>;
    loop {
        for msg in std::mem::take(&mut me.to_mesh) {
            let _ = write_line(&mut w, &msg).await;
        }
        tokio::select! {
            got = r.read() => {
                let Ok(Some(msg)) = got else {
                    me.say(say("agent_proxy.connection_gone", &[]), false);
                    code = Some(1);
                    break;
                };
                match msg["op"].as_str() {
                    Some("out") => {
                        let line = msg["line"].as_str().map_or_else(|| crate::text::str_of(&msg["line"]), str::to_owned);
                        let said: Value = serde_json::from_str(&line)
                            .unwrap_or_else(|_| json!({"type": "_stderr", "text": line}));
                        if said["type"] == "system" && said["subtype"] == "baude_pi_session" {
                            let pi = me.start.pi.as_ref().and_then(|sid| {
                                PI_SESSIONS.lock().unwrap().get(&(pi_root(), sid.clone())).cloned()
                            });
                            let kept = match pi {
                                Some(pi) => spawn_blocking(move || {
                                    let owned = pi.owner() == Some(key);
                                    pi.file.lock().unwrap().take(&said, owned)
                                })
                                .await
                                .unwrap_or(false),
                                None => false,
                            };
                            if !kept {
                                me.say(say("agent_proxy.pi_not_kept", &[]), false);
                            }
                        } else if said.is_object() {
                            if matches!(said["type"].as_str(), Some("stream_event" | "control_request")) {
                                me.check(&host);
                            }
                            me.emit(bare(said));
                        }
                    }
                    Some("err") => {
                        let line = if crate::state::truthy(&msg["line"]) { crate::text::str_of(&msg["line"]) } else { String::new() };
                        me.say(line, false);
                    }
                    Some("mcp_open") => me.open(&msg["conn"], &msg["name"], &back),
                    Some("mcp") => {
                        if let (Some(conn), Some(line)) = (msg["conn"].as_i64(), msg["line"].as_str())
                            && let Some(tx) = me.relays.get(&conn)
                        {
                            let _ = tx.send(Some(line.to_owned()));
                        }
                    }
                    Some("mcp_close") => {
                        if let Some(conn) = msg["conn"].as_i64() {
                            me.close(conn);
                        }
                    }
                    Some("exit") => {
                        code = Some(msg["code"].as_i64().map_or(1, |c| c as i32));
                        break;
                    }
                    _ => {}
                }
            }
            Some((conn, line)) = backs.recv() => match line {
                Some(line) => me.to_mesh.push(ToMesh::Mcp(wire::Mcp { conn: Some(conn.into()), line: Some(line), ..Default::default() })),
                None => {
                    if me.relays.remove(&conn).is_some() {
                        me.to_mesh.push(ToMesh::McpClose(wire::McpClose { conn: Some(conn.into()), ..Default::default() }));
                    }
                }
            },
            // (taken till it's told to go: a kill in the grace after a stop sent on at once)
            cmd = commands.recv(), if deadline.is_none_or(|(_, kill)| kill) => match cmd {
                Some(Input::Message(v)) => me.to_mesh.push(ToMesh::In(wire::In { line: Some(crate::text::json_str(&v)), ..Default::default() })),
                Some(Input::Stop(true)) => {
                    if deadline.is_none() {
                        me.to_mesh.push(ToMesh::Close(wire::Close::default()));
                        deadline = Some((Instant::now() + Duration::from_secs(GRACE_S), true));
                    }
                }
                _ => {
                    // (it runs on another host: told to go there, and gone 5 s on if it says nothing)
                    me.to_mesh.push(ToMesh::Kill(wire::Kill::default()));
                    deadline = Some((Instant::now() + Duration::from_secs(5), false));
                }
            },
            _ = async { sleep_until(deadline.unwrap().0).await }, if deadline.is_some() => {
                if deadline.unwrap().1 {
                    me.to_mesh.push(ToMesh::Kill(wire::Kill::default()));
                    deadline = Some((Instant::now() + Duration::from_secs(5), false));
                } else {
                    code = Some(-1);
                    break;
                }
            }
            _ = ping.tick() => me.to_mesh.push(ToMesh::Ping(wire::Ping::default())),
        }
    }
    end(&mut me, code, Some(w)).await
}

/// Its end: its tool servers here closed, the channel closed, and the chat told it's gone (code).
async fn end(me: &mut Run, code: Option<i32>, w: Option<crate::platform::LocalClientWrite>) {
    for conn in me.relays.keys().copied().collect::<Vec<_>>() {
        me.close(conn);
    }
    if let Some(mut w) = w {
        let _ = w.shutdown().await;
    }
    me.done.take();
    let _ = me
        .events
        .send(Event::Exit(me.start.sid.clone(), me.key, code));
}

#[cfg(test)]
mod to_mesh_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_goes_to_the_far_run_is_said_as_before() {
        let said = |m: ToMesh| serde_json::to_value(m).unwrap();
        assert_eq!(said(ToMesh::Close(wire::Close::default())), json!({"op": "close"}));
        assert_eq!(said(ToMesh::Kill(wire::Kill::default())), json!({"op": "kill"}));
        assert_eq!(said(ToMesh::Ping(wire::Ping::default())), json!({"op": "ping"}));
        assert_eq!(
            said(ToMesh::McpClose(wire::McpClose { conn: Some(3.into()), ..Default::default() })),
            json!({"op": "mcp_close", "conn": 3})
        );
        assert_eq!(
            said(ToMesh::Mcp(wire::Mcp { conn: Some(3.into()), line: Some("x".into()), ..Default::default() })),
            json!({"op": "mcp", "conn": 3, "line": "x"})
        );
        assert_eq!(said(ToMesh::In(wire::In { line: Some("{}".into()), ..Default::default() })), json!({"op": "in", "line": "{}"}));
        let agent = wire::Agent {
            req: Some(Some(1.into())),
            model: Some("pi/x".into()),
            mode: Some(Some("default".into())),
            effort: Some(None),
            resume: Some(Some("s".into())),
            system_prompt: Some(None),
            persist: Some(true),
            append_system_prompt: Some(None),
            servers: Some(vec!["host".into()]),
            cwd: Some("/w".into()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&agent).unwrap(),
            json!({"op": "agent", "req": 1, "model": "pi/x", "mode": "default", "effort": null, "resume": "s",
                   "system_prompt": null, "persist": true, "append_system_prompt": null, "servers": ["host"], "cwd": "/w"})
        );
    }
}

#[cfg(all(test, unix))]
mod far_tests;
