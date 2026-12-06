//! Meta's session (metaagent.Agent, on baudelib's ClaudeProc): a Claude Code process speaking stream-json, its own
//! tools through the relay (baude_mcp::relay) on the app's socket, the mesh's through this machine's host process,
//! Claude Code's Read, Grep and Glob always and, on Claude's models with Run commands on, Bash, Edit, Write, WebFetch
//! and WebSearch in its Auto mode. What it says comes back as [`Event::Agent`](super::Event) lines on the window's
//! channel, its end as [`Event::AgentExit`](super::Event); [`super::core`] makes the reply of them.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc::{UnboundedSender, unbounded_channel},
};

use super::{COMMAND_TOOLS, EDIT_TOOLS, NAME, READ_TOOLS, core::Event, text::say};

/// Its session's environment: its MCP tools loaded at the start, no auto memory, no claude.ai connectors, no
/// telemetry or update checks.
pub const AGENT_ENV: [(&str, &str); 4] = [
    ("ENABLE_TOOL_SEARCH", "false"),
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
    ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
];

/// How many tokens a session's window holds, by what runs its model, till the session says.
pub fn window_of(model: &str) -> Option<u64> {
    match program(model) {
        "claude" => Some(if model.contains("[1m]") { 1_000_000 } else { 200_000 }),
        "codex" => Some(200_000),
        "pi" => Some(32_768),
        "apple" => Some(4_096),
        _ => None,
    }
}

/// The program a model runs on (models.model_program): Claude Code, Codex, apple-claude, or pi-claude.
pub fn program(model: &str) -> &'static str {
    if matches!(model, "opus" | "sonnet" | "haiku" | "fable") || model.starts_with("claude-") {
        return "claude";
    }
    if let Some(rest) = model.strip_prefix("agent/") {
        return if rest.split_once('/').is_some_and(|(_, v)| v == "apple") { "apple" } else { "pi" };
    }
    if model.starts_with("codex/") {
        return "codex";
    }
    if model.starts_with("antigravity/") {
        return "antigravity";
    }
    if model == "apple" {
        return "apple";
    }
    if model.starts_with("ollama/") || model.starts_with("openai/") || model.starts_with("mlx-") {
        return "pi";
    }
    "claude"
}

/// Whether a model is one Meta runs commands on: Claude's, run by claude here.
pub fn takes_commands(model: &str) -> bool {
    program(model) == "claude" && !model.starts_with("agent/")
}

/// Baude's checkout: BAUDE_REPO, else the folder above this program's (or the working folder) that has
/// baude_headless.py.
pub fn repo() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BAUDE_REPO").map(PathBuf::from)
        && dir.join("baude_headless.py").exists()
    {
        return Some(dir);
    }
    let starts = [std::env::current_exe().ok(), std::env::current_dir().ok()];
    for start in starts.into_iter().flatten() {
        for dir in start.ancestors() {
            if dir.join("baude_headless.py").exists() {
                return Some(dir.to_path_buf());
            }
        }
    }
    None
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| is_executable(p))
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// The claude binary (claude.claude_exe): BAUDE_CLAUDE if it's there, else claude on PATH, else claude's installer's
/// place, else (macOS) the newest the Claude desktop app keeps.
pub fn claude_exe() -> PathBuf {
    if let Some(exe) = std::env::var_os("BAUDE_CLAUDE").map(PathBuf::from) {
        if exe.components().count() > 1 && is_executable(&exe) {
            return exe;
        }
        if let Some(found) = exe.to_str().and_then(on_path) {
            return found;
        }
    }
    if let Some(found) = on_path("claude") {
        return found;
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let local = home.join(".local/bin/claude");
        if is_executable(&local) {
            return local;
        }
        if cfg!(target_os = "macos") {
            let base = home.join("Library/Application Support/Claude/claude-code");
            let mut found: Vec<PathBuf> = std::fs::read_dir(&base)
                .into_iter()
                .flatten()
                .flatten()
                .flat_map(|v| std::fs::read_dir(v.path()).into_iter().flatten().flatten())
                .map(|b| b.path().join("claude.app/Contents/MacOS/claude"))
                .filter(|p| is_executable(p))
                .collect();
            found.sort();
            if let Some(last) = found.pop() {
                return last;
            }
        }
    }
    PathBuf::from("claude")
}

/// What runs a model that isn't claude: apple-claude or pi-claude, if it's here.
fn runner(program: &str) -> Option<PathBuf> {
    let (var, place) = match program {
        "apple" => ("BAUDE_APPLE_CLAUDE", "apple-claude/.build/release/apple-claude"),
        "pi" => ("BAUDE_PI_CLAUDE", "pi-claude/pi-claude"),
        _ => return None,
    };
    std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| repo().map(|r| r.join(place)))
        .filter(|p| is_executable(p))
}

/// What starts the host's mesh tools as Meta's MCP server (agentproxy.HEADLESS mesh-tools --as-meta): the
/// checkout's baude_headless.py, else the installed baude-headless; None if neither is here.
pub fn mesh_server() -> Option<Value> {
    let socket = crate::connection::socket_path().ok()?;
    let socket = socket.to_string_lossy().into_owned();
    if let Some(repo) = repo() {
        let python = on_path("python3").unwrap_or_else(|| PathBuf::from("python3"));
        return Some(json!({"command": python, "args": [repo.join("baude_headless.py"), "mesh-tools",
            "--as-meta", "--socket", socket]}));
    }
    let installed = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin/baude-headless"))?;
    is_executable(&installed).then(|| json!({"command": installed, "args": ["mesh-tools", "--as-meta", "--socket", socket]}))
}

/// The mesh's tools, as Meta's let through unasked (meshtools.SCHEMAS' names).
pub const MESH_TOOLS: [&str; 7] = [
    "hosts",
    "subscriptions",
    "chats",
    "read_chat",
    "search_chats",
    "message_chat",
    "start_session",
];

/// How a session's started: what a window gives for one.
pub struct Spec {
    pub model: String,
    pub effort: Option<String>,
    pub commands: bool,
    pub system: String,
    pub tools: Vec<Value>,
    pub cwd: PathBuf,
    pub roots: Vec<PathBuf>,
    /// The relay's command and the arguments before its own (`<exe> --meta-relay`).
    pub relay: (PathBuf, Vec<String>),
    pub socket: PathBuf,
    pub token: String,
}

/// A session of Meta's.
pub struct Agent {
    pub id: u64,
    pub model: String,
    pub effort: Option<String>,
    pub commands: bool,
    pub program: &'static str,
    /// What runs it, as the runtime part says it.
    pub runs: String,
    pub window: Option<u64>,
    /// Its instructions' and tools' tokens, at most.
    pub overhead: u64,
    pub token: String,
    pub cwd: PathBuf,
    pub roots: Vec<PathBuf>,
    /// Paths the user referenced: read when it asks.
    pub allowed: BTreeSet<PathBuf>,
    /// Its first message not sent yet: what its window holds asked first.
    pub fresh: bool,
    pub closed: bool,
    /// The mode claude says the session's in.
    pub started_mode: Option<String>,
    pub stderr: VecDeque<String>,
    pub pid: Option<u32>,
    /// The control requests it's made, by id: what their answers are for.
    pub answers: HashMap<String, String>,
    pub init_rid: String,
    /// What a window's settings said as it started: another of these, another session.
    pub key: String,
    stdin: UnboundedSender<Value>,
    req: u64,
}

impl Agent {
    /// Started, its lines going to events as Event::Agent { id }, its end as Event::AgentExit { id }. Needs a Tokio
    /// runtime. Err: what to say ("Couldn't run <model> (<why>).").
    pub fn start(id: u64, key: String, spec: Spec, events: UnboundedSender<Event>) -> Result<Self, String> {
        let program = program(&spec.model);
        let commands = spec.commands && takes_commands(&spec.model);
        let exe = match program {
            "claude" => claude_exe(),
            "apple" | "pi" => runner(program).ok_or_else(|| {
                if program == "apple" {
                    say("meta.apple_not_built", &[])
                } else {
                    say("meta.runner_missing", &[("program", program)])
                }
            })?,
            other => return Err(say("meta.runner_missing", &[("program", other)])),
        };
        let runs = if program == "claude" { "claude".to_owned() } else { format!("{program}-claude") };
        let mut servers = serde_json::Map::new();
        let mut relay_args: Vec<Value> = spec.relay.1.iter().map(|a| json!(a)).collect();
        relay_args.extend([json!("meta"), json!(NAME), json!("text"), json!(spec.socket), json!(spec.token)]);
        servers.insert("meta".into(), json!({"command": spec.relay.0, "args": relay_args}));
        let mesh = program != "apple";
        if mesh && let Some(server) = mesh_server() {
            servers.insert("mesh".into(), server);
        }
        let mesh = servers.contains_key("mesh");
        let config = json!({"mcpServers": servers});
        let mut allowed: Vec<String> = spec
            .tools
            .iter()
            .filter_map(|t| t["name"].as_str())
            .map(|n| format!("mcp__meta__{n}"))
            .collect();
        if mesh {
            allowed.extend(MESH_TOOLS.iter().map(|t| format!("mcp__mesh__{t}")));
        }
        let mut tools: Vec<&str> = READ_TOOLS.to_vec();
        if commands {
            tools.extend(COMMAND_TOOLS);
        }
        let mode = if commands { "auto" } else { "default" };
        let mut args: Vec<String> = vec![
            "-p".into(),
            "--input-format".into(),
            "stream-json".into(),
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
            "--include-partial-messages".into(),
            "--permission-prompt-tool".into(),
            "stdio".into(),
        ];
        if program == "claude" {
            args.extend(["--permission-mode".into(), if mode == "default" { "manual".into() } else { mode.into() }]);
        }
        args.extend(["--model".into(), spec.model.clone()]);
        let effort = if matches!(program, "claude" | "pi") { spec.effort.clone() } else { None };
        if let Some(effort) = &effort {
            args.extend(["--effort".into(), effort.clone()]);
        }
        args.extend([
            "--system-prompt".into(),
            spec.system.clone(),
            "--tools".into(),
            tools.join(","),
            "--mcp-config".into(),
            config.to_string(),
            "--strict-mcp-config".into(),
            "--allowedTools".into(),
            allowed.join(","),
            "--no-session-persistence".into(),
            "--disable-slash-commands".into(),
            "--setting-sources".into(),
            String::new(),
        ]);
        for root in &spec.roots {
            args.extend(["--add-dir".into(), root.to_string_lossy().into_owned()]);
        }
        let mut command = Command::new(&exe);
        command
            .args(&args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in AGENT_ENV {
            command.env(k, v);
        }
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .spawn()
            .map_err(|e| say("meta.couldnt_run", &[("model", &spec.model), ("why", &e.to_string())]))?;
        let pid = child.id();
        let (stdin_tx, mut stdin_rx) = unbounded_channel::<Value>();
        let mut stdin = child.stdin.take();
        tokio::spawn(async move {
            while let Some(msg) = stdin_rx.recv().await {
                let Some(pipe) = stdin.as_mut() else { break };
                let mut line = msg.to_string();
                line.push('\n');
                if pipe.write_all(line.as_bytes()).await.is_err() || pipe.flush().await.is_err() {
                    break;
                }
            }
        });
        if let Some(err) = child.stderr.take() {
            let events = events.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if !line.trim().is_empty() {
                        let _ = events.send(Event::Agent { id, msg: json!({"type": "_stderr", "text": line}) });
                    }
                }
            });
        }
        let out = child.stdout.take();
        tokio::spawn(async move {
            if let Some(out) = out {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    let msg = match serde_json::from_str::<Value>(line) {
                        Ok(msg @ Value::Object(_)) => msg,
                        _ => json!({"type": "_stderr", "text": line}),
                    };
                    let _ = events.send(Event::Agent { id, msg });
                }
            }
            let code = child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1);
            let _ = events.send(Event::AgentExit { id, code });
        });
        let overhead = ((spec.system.len() + serde_json::to_string(&spec.tools).map_or(0, |s| s.len()))
            / super::CHARS_PER_TOKEN) as u64;
        let mut agent = Self {
            id,
            model: spec.model.clone(),
            effort,
            commands,
            program,
            runs,
            window: window_of(&spec.model),
            overhead,
            token: spec.token,
            cwd: spec.cwd,
            roots: spec.roots.iter().map(|r| r.canonicalize().unwrap_or_else(|_| r.clone())).collect(),
            allowed: BTreeSet::new(),
            fresh: true,
            closed: false,
            started_mode: None,
            stderr: VecDeque::new(),
            pid,
            answers: HashMap::new(),
            init_rid: String::new(),
            key,
            stdin: stdin_tx,
            req: 0,
        };
        agent.init_rid = agent.control(json!({"subtype": "initialize", "hooks": null, "perTaskStopAffordance": true}));
        Ok(agent)
    }

    pub fn send(&self, msg: Value) {
        let _ = self.stdin.send(msg);
    }

    /// A message from the user.
    pub fn user(&self, text: &str) {
        self.send(json!({"type": "user", "message": {"role": "user", "content": text},
            "parent_tool_use_id": null, "session_id": ""}));
    }

    /// A control request; its id.
    pub fn control(&mut self, request: Value) -> String {
        self.req += 1;
        let rid = format!("baude_{}", self.req);
        self.send(json!({"type": "control_request", "request_id": rid, "request": request}));
        rid
    }

    pub fn respond(&self, request_id: &str, response: Value) {
        self.send(json!({"type": "control_response",
            "response": {"subtype": "success", "request_id": request_id, "response": response}}));
    }

    /// Asks how much of its window it's used (get_context_usage): its answer comes as a control_response, `for`
    /// what it's for.
    pub fn ask_usage(&mut self, what: &str) {
        let rid = self.control(json!({"subtype": "get_context_usage"}));
        self.answers.insert(rid, what.to_owned());
    }

    /// Told to end (SIGTERM to its group), and killed outright 3 s later if it's still there.
    pub fn kill(&mut self) {
        self.closed = true;
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            use rustix::process::{Pid, Signal, kill_process_group};
            if let Some(group) = Pid::from_raw(pid as i32) {
                let _ = kill_process_group(group, Signal::TERM);
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    let _ = kill_process_group(group, Signal::KILL);
                });
            }
        }
    }

    fn real(&self, path: &str) -> PathBuf {
        let path = if let Some(rest) = path.strip_prefix("~/") {
            std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest)
        } else {
            PathBuf::from(path)
        };
        let path = if path.is_absolute() { path } else { self.cwd.join(path) };
        path.canonicalize().unwrap_or(path)
    }

    /// Whether a path is one it reads without asking: under a root, or referenced.
    pub fn may_read(&self, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let path = self.real(path);
        self.allowed.contains(&path)
            || self
                .roots
                .iter()
                .chain(self.allowed.iter().filter(|p| p.is_dir()))
                .any(|root| path.starts_with(root))
    }

    /// The user let it read a path: read again without asking.
    pub fn allow(&mut self, path: &str) {
        let real = self.real(path);
        self.allowed.insert(real);
    }
}

/// What to do with a tool Claude Code asks to use (Agent.permission): let it, refuse it (why), or ask the user.
pub enum Permission {
    Allow,
    Deny(String),
    Ask,
}

/// Agent.permission: its own tools and the mesh's, and reads under its folders, let through; AskUserQuestion
/// refused (a question's asked in its reply); reads elsewhere, and commands on Claude's models, put to the user; the
/// rest refused.
pub fn permission(agent: &Agent, name: &str, input: &Value) -> Permission {
    let path = input["file_path"].as_str().or(input["path"].as_str()).unwrap_or("");
    if name.starts_with("mcp__meta__") || name.starts_with("mcp__mesh__") || READ_TOOLS.contains(&name) && agent.may_read(path) {
        Permission::Allow
    } else if READ_TOOLS.contains(&name) || agent.commands && COMMAND_TOOLS.contains(&name) {
        let _ = EDIT_TOOLS;
        Permission::Ask
    } else if name == "AskUserQuestion" {
        Permission::Deny("Ask the user in your reply instead; they answer there.".into())
    } else if COMMAND_TOOLS.contains(&name) {
        Permission::Deny(format!(
            "{NAME} doesn't run commands or edit files here (Settings → Meta → Run commands, on Claude's models): say \
             what the user would run."
        ))
    } else {
        Permission::Deny(format!("{NAME} reads, and acts with its own tools: it doesn't use {name}."))
    }
}
