use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::mpsc,
    time::{Instant, sleep_until},
};

use crate::state::{GRACE_S, Session, home};

/// How long a turn's result waits, so the transcript lines claude writes with it are counted in its end.
const RESULT_SETTLE: std::time::Duration = std::time::Duration::from_millis(5);

pub(crate) enum Event {
    Message(String, u32, Value),
    Exit(String, u32, Option<i32>),
}

pub(crate) enum Input {
    Message(Value),
    Stop(bool),
}

/// What an agent's program says, as Claude Code's stream-json: claude's lines as they are (Claude); Codex's App
/// Server's and agy's translated (codex.rs, antigravity.rs). Each is called on its agent's task, one at a time.
pub(crate) trait Wire: Send + 'static {
    /// As it's started: what it's sent first.
    fn start(&mut self, _io: &mut Io) {}
    /// A line of its stdout.
    fn out(&mut self, line: &str, io: &mut Io);
    /// A line of its stderr.
    fn err(&mut self, line: &str, io: &mut Io) {
        if !line.trim().is_empty() {
            io.emit.push(json!({"type":"_stderr","text":line.trim()}));
        }
    }
    /// A message for it, in Claude Code's terms.
    /// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
    fn input(&mut self, msg: Value, io: &mut Io);
    /// What a blocking job it asked for (Io::jobs) came back with; its stdout isn't read till then.
    /// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
    fn back(&mut self, _back: Value, _io: &mut Io) {}
    /// The time it asked to be woken at (Io::wake) come.
    fn tick(&mut self, _io: &mut Io) {}
}

/// What a Wire's call does: lines sent on as Claude Code's (emit), lines written to the program (write), jobs run
/// off the task (jobs), and it told to end (kill) or its stdin closed (close).
#[derive(Default)]
pub(crate) struct Io {
    /// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
    pub emit: Vec<Value>,
    /// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
    pub write: Vec<Value>,
    pub settle: bool,
    pub kill: bool,
    pub close: bool,
    /// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
    pub jobs: Vec<Box<dyn FnOnce() -> Value + Send>>,
    /// Woken (tick) this long from now (Some(Some)), or not (Some(None)); None: as it was.
    pub wake: Option<Option<Duration>>,
}

/// Claude Code's own stream-json, as it is.
struct Claude;

impl Wire for Claude {
    fn out(&mut self, line: &str, io: &mut Io) {
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            if value.is_object() {
                io.settle |= value["type"] == "result";
                io.emit.push(value);
            }
        } else if !line.trim().is_empty() {
            io.emit.push(json!({"type":"_stderr","text":line.trim(),"claude":true}));
        }
    }

    /// (Claude Code's own stderr: marked as Claude's, which heads say as its stderr; another program's lines, and the
    /// host's own notes, are said as they are)
    fn err(&mut self, line: &str, io: &mut Io) {
        if !line.trim().is_empty() {
            io.emit.push(json!({"type":"_stderr","text":line.trim(),"claude":true}));
        }
    }

    /// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
    fn input(&mut self, msg: Value, io: &mut Io) {
        io.write.push(msg);
    }
}

/// A line to the agent: compact JSON, then a line break.
/// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
async fn write_py_line<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    value: &Value,
) -> io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut line = crate::text::json_str(value).into_bytes();
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}

pub(crate) struct Agent {
    /// What its events are known by: its process's id, or a proxied run's own number (proxied.rs).
    pid: u32,
    /// Whether it's a process here (a proxied run's isn't).
    local: bool,
    input: mpsc::UnboundedSender<Input>,
    pub stopping: bool,
    pub restarting: bool,
    pub initializing: bool,
}

/// What a contained agent has of the host's environment: what programs need to run, and nothing that signs in.
fn plain_env(all: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    const KEPT: [&str; 17] = [
        "HOME", "PATH", "USER", "LOGNAME", "SHELL", "LANG", "TERM", "TMPDIR", "TZ", "SSL_CERT_FILE", "SSL_CERT_DIR", "NIX_SSL_CERT_FILE",
        "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME",
    ];
    all.filter(|(name, _)| name.to_str().is_some_and(|n| KEPT.contains(&n) || n.starts_with("LC_"))).collect()
}

impl Agent {
    pub fn spawn(
        session: &Session,
        resumed: bool,
        told: Option<String>,
        bot_folder: Option<&std::path::Path>,
        events: mpsc::UnboundedSender<Event>,
        tools: Option<crate::agenttools::Tools>,
        contained: Option<String>,
    ) -> io::Result<Self> {
        let program = crate::models::model_program(session.meta.model.as_deref());
        if matches!(program, "apple" | "pi") {
            return Self::spawn_program(program, session, told, events, tools);
        }
        let exe = claude().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Claude Code isn't installed")
        })?;
        let mut command = Command::new(&exe);
        let mode = session.meta.mode.as_deref().filter(|s| !s.is_empty()).unwrap_or("default");
        command.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
            "--forward-subagent-text",
            "--permission-mode",
            if mode == "default" { "manual" } else { mode },
        ]);
        if let Some(model) = session.meta.model.as_deref().filter(|s| !s.is_empty()) {
            command.args(["--model", model]);
        }
        let sid = session.meta.cli_id.as_deref().filter(|s| !s.is_empty()).unwrap_or_else(|| session.session_id());
        if let Some(source) = session.meta.fork_from.as_deref().filter(|s| !s.is_empty()).filter(|_| !resumed && !session.meta.desktop) {
            command.args([
                "--resume",
                source,
                "--fork-session",
                "--session-id",
                session.session_id(),
            ]);
        } else {
            command.args([if resumed { "--resume" } else { "--session-id" }, sid]);
        }
        if let Some(effort) = session.meta.effort.as_deref().filter(|s| !s.is_empty()) {
            command.args(["--effort", effort]);
        }
        if session.meta.ephemeral {
            command.arg("--no-session-persistence");
        }
        // (Claude in Chrome, as claude --chrome: browser use, in the browser you're signed in to; off with
        // BAUDE_CHROME=0, and for a claude too old to know it)
        if contained.is_none() && chrome_wanted(env::var("BAUDE_CHROME").ok().as_deref(), || has_flag(&exe, "--chrome")) {
            command.arg("--chrome");
        }
        // Contained: its sandbox and what it's kept from (policy::claude_settings). No settings but those: a list in them
        // is added to the same list in the user's or a project's, which could let commands out; nor their hooks and MCP
        // servers, which run outside it.
        if let Some(settings) = &contained {
            command.args(["--settings", settings, "--setting-sources", "", "--strict-mcp-config", "--no-chrome"]);
        }
        // (a copy that only answers: no tools at all)
        if session.meta.asks {
            command.args(["--tools", ""]);
        }
        let options = &session.meta.options;
        // (a Bot's memory folder its to edit, never asked about: its --add-dir and Edit/Write rules)
        let bot_rules: Vec<String> = bot_folder
            .map(|f| ["Edit", "Write"].iter().map(|tool| format!("{tool}(/{}/**)", f.display())).collect())
            .unwrap_or_default();
        let tool_rules: &[String] = tools.as_ref().map_or(&[], |t| &t.rules);
        match (&options.system, &told) {
            // (what the host tells every chat, after its own system prompt)
            (Some(own), Some(told)) => command.args(["--append-system-prompt", &format!("{own}\n\n{told}")]),
            (None, Some(told)) => command.args(["--append-system-prompt", told]),
            (Some(own), None) => command.args(["--append-system-prompt", own]),
            (None, None) => &mut command,
        };
        if !options.add_dirs.is_empty() {
            command.arg("--add-dir").args(&options.add_dirs);
        }
        if let Some(folder) = bot_folder {
            command.arg("--add-dir").arg(folder);
        }
        // (the host's tool servers' tools never asked about: their rules first, the chat's own after them)
        if !tool_rules.is_empty() || !bot_rules.is_empty() || !options.allowed_tools.is_empty() {
            command
                .arg("--allowedTools")
                .args(tool_rules)
                .args(&bot_rules)
                .args(&options.allowed_tools);
        }
        if !options.disallowed_tools.is_empty() {
            command.arg("--disallowedTools").args(&options.disallowed_tools);
        }
        // (Claude's fast mode, as it was left, where its model and its claude have it: #440)
        if session.meta.fast
            && crate::models::fast_capable(session.meta.model.as_deref())
            && has_flag(&exe, "--fast-mode")
        {
            command.args(["--fast-mode", "on"]);
        }
        if let Some(tools) = &tools {
            command.args(["--mcp-config", &tools.config()]);
        }
        for (key, _) in env::vars_os() {
            if key.to_string_lossy().starts_with("CLAUDE_CODE_")
                || ["CLAUDECODE", "CLAUDE_PID", "CLAUDE_EFFORT"]
                    .iter()
                    .any(|name| key == *name)
            {
                command.env_remove(key);
            }
        }
        // (a head's tools (Meta's): every one's schema in its prompt from the start, not deferred behind ToolSearch,
        // where Meta never found frame and told the owner nothing could split the window: 2026-12-13)
        if !session.meta.app_tools.is_empty() {
            command.env("ENABLE_TOOL_SEARCH", "false");
        }
        if contained.is_some() {
            // (its commands see its environment: none of the host's keys, nor a way to its tools' socket. Claude Code's own
            // way to clear its commands' environment isn't used: it also puts Plan and Accept Edits back to Manual)
            command.env_clear().envs(plain_env(env::vars_os()));
        }
        let shell = tools.as_ref().filter(|_| contained.is_none()).map(|t| t.shell_env(&session.environment)).unwrap_or_default();
        command.current_dir(Some(session.meta.cwd.as_str()).unwrap_or(".")).envs(&session.environment).envs(shell);
        // (its Claude account's sign-in)
        let token = crate::accounts::claude_account(&session.meta, &mut command)?;
        let agent = Self::run(
            command,
            Box::new(Claude),
            session.session_id().to_owned(),
            events,
        );
        drop(token);
        let agent = agent?;
        agent.send(
            json!({"type":"control_request","request_id":"baude_1","request":{
                "subtype":"initialize","hooks":null,"perTaskStopAffordance":true
            }}),
        );
        Ok(agent)
    }

    /// apple-claude's or pi-claude's run of a chat (then claude's own arguments): claude's stream-json
    /// flags, Manual (neither has claude's modes), --model, the chat's id to --resume (each takes the id it reports
    /// from it), pi's effort; pi told what a chat's told (a Bot's memory, the Shared docs) and given the host's tools.
    fn spawn_program(
        program: &str,
        session: &Session,
        told: Option<String>,
        events: mpsc::UnboundedSender<Event>,
        tools: Option<crate::agenttools::Tools>,
    ) -> io::Result<Self> {
        let exe = if program == "apple" {
            crate::models::apple_exe().ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "apple-claude isn't built")
            })?
        } else {
            crate::models::pi_exe()
        };
        let mut command = Command::new(&exe);
        command.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
            "--forward-subagent-text",
            "--permission-mode",
            "manual",
        ]);
        if let Some(model) = session.meta.model.as_deref().filter(|s| !s.is_empty()) {
            command.args(["--model", model]);
        }
        let sid = session.meta.cli_id.as_deref().filter(|s| !s.is_empty()).unwrap_or_else(|| session.session_id());
        command.args(["--resume", sid]);
        // (Meta's: its prompt in place of the program's own, its tools and what it reads files with)
        let meta = session.meta.local_meta();
        if meta {
            if let Some(system) = &session.meta.options.system {
                command.args(["--system-prompt", system]);
            }
            command.args(["--tools", &crate::agenttools::READS.join(",")]);
        }
        if meta && program == "apple" && let Some(tools) = &tools {
            command.args(["--mcp-config", &tools.config()]);
        }
        if program == "pi" {
            if let Some(effort) = session.meta.effort.as_deref().filter(|s| !s.is_empty()) {
                command.args(["--effort", effort]);
            }
            if let Some(told) = &told {
                command.args(["--append-system-prompt", told]);
            }
            if let Some(tools) = &tools {
                command.args(["--mcp-config", &tools.config()]);
            }
        }
        for (key, _) in env::vars_os() {
            if key.to_string_lossy().starts_with("CLAUDE_CODE_")
                || ["CLAUDECODE", "CLAUDE_PID", "CLAUDE_EFFORT"]
                    .iter()
                    .any(|name| key == *name)
            {
                command.env_remove(key);
            }
        }
        command
            .current_dir(Some(session.meta.cwd.as_str()).unwrap_or("."))
            .envs(&session.environment)
            .envs(tools.as_ref().map(|t| t.shell_env(&session.environment)).unwrap_or_default());
        let agent = Self::run(
            command,
            Box::new(Claude),
            session.session_id().to_owned(),
            events,
        )?;
        agent.send(
            json!({"type":"control_request","request_id":"baude_1","request":{
                "subtype":"initialize","hooks":null,"perTaskStopAffordance":true
            }}),
        );
        Ok(agent)
    }

    /// command started (its stdio piped, a process group of its own) and spoken to through wire: what it says sent
    /// on events as Claude Code's stream-json, what it's sent given to wire; told to stop, asked (stdin closed), then
    /// told (SIGTERM), then killed.
    pub fn run(
        mut command: Command,
        mut wire: Box<dyn Wire>,
        sid: String,
        events: mpsc::UnboundedSender<Event>,
    ) -> io::Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        crate::platform::detach_tokio(&mut command);
        let mut child = command.spawn()?;
        let pid = child.id().expect("started child");
        let mut stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        let mut stderr = BufReader::new(child.stderr.take().expect("piped stderr")).lines();
        let (input, mut commands) = mpsc::unbounded_channel();
        let (backs_tx, mut backs) = mpsc::unbounded_channel::<Value>();
        tokio::spawn(async move {
            let mut out_open = true;
            let mut err_open = true;
            let mut commands_open = true;
            let mut deadline = None;
            // Told to go (SIGTERM) at the first deadline when it was asked first; killed at the next.
            let mut term_next = false;
            let mut exit = None;
            let mut jobs = 0usize; // (blocking jobs wire's waiting on: its stdout read once they're back, in order)
            let mut io = Io::default();
            let mut wake_at: Option<Instant> = None;
            wire.start(&mut io);
            loop {
                if let Some(wake) = io.wake.take() {
                    wake_at = wake.map(|d| Instant::now() + d);
                }
                for job in io.jobs.drain(..) {
                    jobs += 1;
                    let back = backs_tx.clone();
                    tokio::task::spawn_blocking(move || {
                        let _ = back.send(job());
                    });
                }
                for value in io.write.drain(..) {
                    if let Some(writer) = stdin.as_mut()
                        && !matches!(
                            tokio::time::timeout(
                                Duration::from_secs(3),
                                write_py_line(writer, &value)
                            )
                            .await,
                            Ok(Ok(()))
                        )
                    {
                        stdin.take();
                    }
                }
                if !io.emit.is_empty() {
                    if std::mem::take(&mut io.settle) {
                        // (a turn's end is read from its transcript's size: what claude writes in it as it says
                        // it's done, written first)
                        tokio::time::sleep(RESULT_SETTLE).await;
                    }
                    for value in io.emit.drain(..) {
                        let _ = events.send(Event::Message(sid.clone(), pid, value));
                    }
                }
                if std::mem::take(&mut io.kill) && exit.is_none() {
                    // (it can't go on: told to end, and killed if it hasn't 3 s on)
                    stdin.take();
                    crate::platform::terminate_group(pid);
                    term_next = false;
                    deadline = Some(Instant::now() + Duration::from_secs(3));
                }
                if std::mem::take(&mut io.close) {
                    stdin.take();
                }
                if exit.is_some() && !out_open && !err_open {
                    break;
                }
                tokio::select! {
                    line = stdout.next_line(), if out_open && jobs == 0 => match line {
                        Ok(Some(line)) => wire.out(&line, &mut io),
                        _ => out_open = false,
                    },
                    line = stderr.next_line(), if err_open => match line {
                        Ok(Some(line)) => wire.err(&line, &mut io),
                        _ => err_open = false,
                    },
                    back = backs.recv(), if jobs > 0 => {
                        jobs -= 1;
                        if let Some(back) = back {
                            wire.back(back, &mut io);
                        }
                    },
                    command = commands.recv(), if commands_open && exit.is_none() => match command {
                        Some(Input::Message(value)) => wire.input(value, &mut io),
                        Some(Input::Stop(graceful)) => {
                            stdin.take();
                            // Asked first (stdin closed); half the grace on, told to (SIGTERM); at its end, killed.
                            if !graceful {
                                crate::platform::terminate_group(pid);
                            }
                            term_next = graceful;
                            deadline = Some(Instant::now() + Duration::from_secs(if graceful { GRACE_S / 2 } else { 3 }));
                        }
                        None => {
                            commands_open = false;
                            stdin.take();
                            deadline.get_or_insert(Instant::now() + Duration::from_secs(5));
                        }
                    },
                    status = child.wait(), if exit.is_none() => {
                        exit = Some(status.ok().and_then(crate::platform::exit_code));
                        stdin.take();
                        deadline = Some(Instant::now() + Duration::from_millis(100));
                    }
                    _ = async { sleep_until(wake_at.expect("set wake")).await }, if wake_at.is_some() && exit.is_none() => {
                        wake_at = None;
                        wire.tick(&mut io);
                    }
                    _ = async { sleep_until(deadline.expect("set deadline")).await }, if deadline.is_some() => {
                        if exit.is_some() {
                            break;
                        }
                        if std::mem::take(&mut term_next) {
                            crate::platform::terminate_group(pid);
                            deadline = Some(Instant::now() + Duration::from_secs(GRACE_S - GRACE_S / 2));
                        } else {
                            crate::platform::kill_group(pid);
                            let _ = child.start_kill();
                            deadline = None;
                        }
                    }
                }
            }
            let _ = events.send(Event::Exit(sid, pid, exit.flatten()));
        });
        Ok(Self {
            pid,
            local: true,
            input,
            stopping: false,
            restarting: false,
            initializing: true,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Its process here, if it has one (a proxied run's runs on another host).
    pub fn os_pid(&self) -> Option<u32> {
        self.local.then_some(self.pid)
    }

    /// A proxied run's agent (proxied.rs): known by key, spoken to through input.
    pub(crate) fn proxied(key: u32, input: mpsc::UnboundedSender<Input>) -> Self {
        Self {
            pid: key,
            local: false,
            input,
            stopping: false,
            restarting: false,
            initializing: true,
        }
    }

    /// (Claude Code's stream-json, to an agent or from it: any JSON, the agent's own protocol)
    pub fn send(&self, value: Value) {
        let _ = self.input.send(Input::Message(value));
    }

    pub fn stop(&mut self, graceful: bool, restart: bool) {
        self.stopping = true;
        self.restarting |= restart;
        let _ = self.input.send(Input::Stop(graceful));
    }
}

/// shutil.which: name found on PATH (a path: itself), if it's a runnable file.
pub(crate) fn executable(name: &Path) -> Option<PathBuf> {
    which::which(name).ok()
}

/// Does this claude know flag (an option of a newer one: --chrome)? Its file is searched for it, never run, once per
/// version (its path, size and time): a claude too old for it would refuse to start with it.
/// The flags of claude's that Agent::spawn asks has_flag about.
const FLAGS_ASKED: [&str; 2] = ["--chrome", "--fast-mode"];

/// What claude's binary says of the flags Agent::spawn asks about, found and kept now, off the host's lock: finding
/// them reads the whole binary (hundreds of MB), which the first chat started after the host started, or after
/// claude was updated, did under the lock (186 ms here: BaudeInternal#618). Known already: a look at its size and
/// time, no more. Run at the host's start and by its look, every second, off the lock.
pub(crate) fn warm_flags() {
    if let Some(exe) = claude() {
        for flag in FLAGS_ASKED {
            has_flag(&exe, flag);
        }
    }
}

pub(crate) fn has_flag(exe: &Path, flag: &str) -> bool {
    static FLAGS: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<(String, PathBuf, u64, i128), bool>>,
    > = std::sync::LazyLock::new(Default::default);
    let path = executable(exe).unwrap_or_else(|| exe.to_owned());
    let Ok(path) = fs::canonicalize(&path) else {
        return false;
    };
    let Ok(st) = fs::metadata(&path) else {
        return false;
    };
    let key = (
        flag.to_owned(),
        path.clone(),
        st.len(),
        crate::platform::mtime_ns(&st),
    );
    if let Some(&known) = FLAGS.lock().unwrap().get(&key) {
        return known;
    }
    let Ok(file) = fs::File::open(&path) else {
        return false;
    };
    // (an empty file can't be mapped, so no)
    let Ok(map) = (unsafe { memmap2::Mmap::map(&file) }) else {
        return false;
    };
    let known = memchr::memmem::find(&map, flag.as_bytes()).is_some();
    FLAGS.lock().unwrap().insert(key, known);
    known
}

pub(crate) fn claude() -> Option<PathBuf> {
    claude_from(env::var_os("BAUDE_CLAUDE"))
}

/// The claude to run: the one BAUDE_CLAUDE names if it's there to run, else the one on PATH, else (macOS) the
/// desktop app's newest build: a BAUDE_CLAUDE whose build was cleared away isn't a pin that stops every chat (P261).
fn claude_from(named: Option<std::ffi::OsString>) -> Option<PathBuf> {
    static PASSED_OVER: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashSet<std::ffi::OsString>>,
    > = std::sync::LazyLock::new(Default::default);
    let named = named.filter(|p| !p.is_empty());
    if let Some(found) = named.as_ref().and_then(|p| executable(Path::new(p))) {
        return Some(found);
    }
    if let Some(named) = named
        && PASSED_OVER.lock().unwrap().insert(named.clone())
    {
        // (said once, on stderr: the host process's, in its host.log)
        eprintln!(
            "BAUDE_CLAUDE={} isn't there to run: using the claude found without it",
            named.to_string_lossy()
        );
    }
    executable(Path::new("claude")).or_else(|| {
        if !cfg!(target_os = "macos") {
            return None;
        }
        fs::read_dir(home().join("Library/Application Support/Claude/claude-code"))
            .ok()?
            .flatten()
            .flat_map(|version| {
                let parsed = version.file_name().to_str().and_then(|name| {
                    name.split('.')
                        .map(str::parse::<u64>)
                        .collect::<Result<Vec<_>, _>>()
                        .ok()
                });
                fs::read_dir(version.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(move |build| {
                        let path = build.path().join("claude.app/Contents/MacOS/claude");
                        Some((
                            parsed.clone()?,
                            fs::metadata(&path).ok()?.modified().ok()?,
                            executable(&path)?,
                        ))
                    })
            })
            .max()
            .map(|(_, _, path)| path)
    })
}

/// Whether a claude starts with --chrome: unless BAUDE_CHROME=0, if it knows the flag (one too old for it would refuse
/// to start with it).
fn chrome_wanted(setting: Option<&str>, knows: impl FnOnce() -> bool) -> bool {
    setting != Some("0") && knows()
}

#[cfg(test)]
mod finding_claude {
    use super::*;

    fn runnable(dir: &Path, name: &str, body: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    #[test]
    fn settings_controls_at_the_agent_boundary() {
        let mut adapter = Claude;
        for kind in ["apply_flag_settings", "mcp_set_servers", "update_environment_variables"] {
            let mut io = Io::default();
            let request = json!({"type":"control_request","request_id":"settings","request":{
                "subtype":kind,"settings":{"effortLevel":"low"}}});
            // The same stream adapter serves Claude, Apple and Pi.
            adapter.input(request.clone(), &mut io);
            assert_eq!(io.write, [request]);
        }
    }

    #[test]
    fn chrome_is_asked_for_only_of_a_claude_that_knows_it_unless_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let new = runnable(dir.path(), "new-claude", b"#!/bin/sh\n# options: --chrome --fast-mode\n");
        let old = runnable(dir.path(), "old-claude", b"#!/bin/sh\n# options: --verbose\n");
        assert!(has_flag(&new, "--chrome") && has_flag(&new, "--fast-mode"));
        assert!(!has_flag(&old, "--chrome"));
        assert!(chrome_wanted(None, || has_flag(&new, "--chrome")));
        assert!(chrome_wanted(Some("1"), || has_flag(&new, "--chrome")));
        assert!(!chrome_wanted(Some("0"), || has_flag(&new, "--chrome")), "BAUDE_CHROME=0");
        assert!(!chrome_wanted(None, || has_flag(&old, "--chrome")), "too old for it");
        // (known per build: one updated in place, its size changed, is looked at again)
        fs::write(&old, b"#!/bin/sh\n# options: --verbose --chrome, now\n").unwrap();
        assert!(has_flag(&old, "--chrome"));
    }

    #[test]
    fn a_claude_named_but_gone_isnt_a_pin() {
        let dir = tempfile::tempdir().unwrap();
        let named = runnable(dir.path(), "claude-pinned", b"#!/bin/sh\n");
        assert_eq!(claude_from(Some(named.clone().into())), Some(named));
        let gone = dir.path().join("cleared-away/claude");
        assert_ne!(claude_from(Some(gone.clone().into())), Some(gone.clone()), "not run from where it was");
        assert_eq!(claude_from(Some(gone.into())), claude_from(None), "the one found without it");
    }
}

