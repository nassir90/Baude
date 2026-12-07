use std::{
    env, fs, io,
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use baude_wire::write_line;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::mpsc,
    time::{Instant, sleep_until},
};

use crate::state::{GRACE_S, Session, home, text};

/// How long a turn's result waits, so the transcript lines claude writes with it are counted in its end.
const RESULT_SETTLE: std::time::Duration = std::time::Duration::from_millis(5);

pub(crate) enum Event {
    Message(String, u32, Value),
    Exit(String, u32, Option<i32>),
}

enum Input {
    Message(Value),
    Stop(bool),
}

pub(crate) struct Agent {
    pid: u32,
    input: mpsc::UnboundedSender<Input>,
    pub stopping: bool,
    pub restarting: bool,
    pub initializing: bool,
}

impl Agent {
    pub fn spawn(
        session: &Session,
        resumed: bool,
        told: Option<String>,
        events: mpsc::UnboundedSender<Event>,
        tools: Option<crate::agenttools::Tools>,
    ) -> io::Result<Self> {
        let exe = claude().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Claude Code isn't installed")
        })?;
        let mut command = Command::new(exe);
        let mode = text(&session.meta["mode"]).unwrap_or("default");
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
        if let Some(model) = text(&session.meta["model"]) {
            command.args(["--model", model]);
        }
        let sid = text(&session.meta["cli_id"]).unwrap_or_else(|| session.session_id());
        if let Some(source) = text(&session.meta["fork_from"]).filter(|_| !resumed) {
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
        if let Some(effort) = text(&session.meta["effort"]) {
            command.args(["--effort", effort]);
        }
        if session.meta["ephemeral"] == true {
            command.arg("--no-session-persistence");
        }
        for (field, flag) in [
            ("system", "--append-system-prompt"),
            ("add_dirs", "--add-dir"),
            ("allowed_tools", "--allowedTools"),
            ("disallowed_tools", "--disallowedTools"),
        ] {
            let option = &session.meta["options"][field];
            // (the host's tool servers' tools never asked about: their rules first, the chat's own after them)
            if field == "allowed_tools"
                && let Some(tools) = tools.as_ref().filter(|t| !t.rules.is_empty())
            {
                let own: Vec<&str> = text(option).map_or_else(
                    || {
                        option
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect()
                    },
                    |arg| vec![arg],
                );
                command.arg(flag).args(&tools.rules).args(own);
                continue;
            }
            if field == "system"
                && let Some(told) = &told
            {
                // (what the host tells every chat, after its own system prompt)
                let system =
                    text(option).map_or_else(|| told.clone(), |own| format!("{own}\n\n{told}"));
                command.args([flag, &system]);
            } else if let Some(arg) = text(option) {
                command.args([flag, arg]);
            } else if let Some(list) = option.as_array().filter(|list| !list.is_empty()) {
                command
                    .arg(flag)
                    .args(list.iter().filter_map(Value::as_str));
            }
        }
        if let Some(tools) = &tools {
            command.args(["--mcp-config", &baude_wire::py::dumps(&tools.config)]);
            if let Some(settings) = &tools.settings {
                command.args(["--settings", &baude_wire::py::dumps(settings)]);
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
            .current_dir(session.meta["cwd"].as_str().unwrap_or("."))
            .envs(&session.environment)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let pid = child.id().expect("started child");
        let mut stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        let mut stderr = BufReader::new(child.stderr.take().expect("piped stderr")).lines();
        let (input, mut commands) = mpsc::unbounded_channel();
        let sid = session.session_id().to_owned();
        tokio::spawn(async move {
            let mut out_open = true;
            let mut err_open = true;
            let mut commands_open = true;
            let mut deadline = None;
            // Told to go (SIGTERM) at the first deadline when it was asked first; killed at the next.
            let mut term_next = false;
            let mut exit = None;
            loop {
                tokio::select! {
                    line = stdout.next_line(), if out_open => match line {
                        Ok(Some(line)) => {
                            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                                if value.is_object() {
                                    if value["type"] == "result" {
                                        // (a turn's end is read from its transcript's size: what claude writes in
                                        // it as it says it's done, written first, as Python's slower reader always
                                        // sees it)
                                        tokio::time::sleep(RESULT_SETTLE).await;
                                    }
                                    let _ = events.send(Event::Message(sid.clone(), pid, value));
                                }
                            } else if !line.trim().is_empty() {
                                let _ = events.send(Event::Message(sid.clone(), pid, json!({"type":"_stderr","text":line.trim()})));
                            }
                        },
                        _ => out_open = false,
                    },
                    line = stderr.next_line(), if err_open => match line {
                        Ok(Some(line)) if !line.trim().is_empty() => {
                            let _ = events.send(Event::Message(sid.clone(), pid, json!({"type":"_stderr","text":line.trim()})));
                        },
                        Ok(Some(_)) => {},
                        _ => err_open = false,
                    },
                    command = commands.recv(), if commands_open && exit.is_none() => match command {
                        Some(Input::Message(value)) => {
                            if let Some(writer) = stdin.as_mut()
                                && !matches!(tokio::time::timeout(Duration::from_secs(3), write_line(writer, &value)).await, Ok(Ok(())))
                            {
                                stdin.take();
                            }
                        }
                        Some(Input::Stop(graceful)) => {
                            stdin.take();
                            // Asked first (stdin closed); half the grace on, told to (SIGTERM); at its end, killed.
                            if !graceful {
                                signal_group(pid, libc::SIGTERM);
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
                        exit = Some(status.ok().and_then(|status| status.code().or_else(|| status.signal().map(|n| -n))));
                        stdin.take();
                        deadline = Some(Instant::now() + Duration::from_millis(100));
                    }
                    _ = async { sleep_until(deadline.expect("set deadline")).await }, if deadline.is_some() => {
                        if exit.is_some() {
                            break;
                        }
                        if std::mem::take(&mut term_next) {
                            signal_group(pid, libc::SIGTERM);
                            deadline = Some(Instant::now() + Duration::from_secs(GRACE_S - GRACE_S / 2));
                        } else {
                            signal_group(pid, libc::SIGKILL);
                            deadline = None;
                        }
                    }
                }
                if exit.is_some() && !out_open && !err_open {
                    break;
                }
            }
            let _ = events.send(Event::Exit(sid, pid, exit.flatten()));
        });
        let agent = Self {
            pid,
            input,
            stopping: false,
            restarting: false,
            initializing: true,
        };
        agent.send(
            json!({"type":"control_request","request_id":"baude_1","request":{
                "subtype":"initialize","hooks":null,"perTaskStopAffordance":true
            }}),
        );
        Ok(agent)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn send(&self, value: Value) {
        let _ = self.input.send(Input::Message(value));
    }

    pub fn stop(&mut self, graceful: bool, restart: bool) {
        self.stopping = true;
        self.restarting |= restart;
        let _ = self.input.send(Input::Stop(graceful));
    }
}

fn signal_group(pid: u32, signal: i32) {
    // The child was started as the leader of this process group.
    unsafe { libc::kill(-(pid as i32), signal) };
}

pub(crate) fn executable(name: &Path) -> Option<PathBuf> {
    let executable = |path: &Path| {
        fs::metadata(path).is_ok_and(|st| st.is_file() && st.permissions().mode() & 0o111 != 0)
    };
    if name.components().count() > 1 {
        return executable(name).then(|| name.to_owned());
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .map(|p| p.join(name))
        .find(|p| executable(p))
}

pub(crate) fn claude() -> Option<PathBuf> {
    env::var_os("BAUDE_CLAUDE")
        .and_then(|p| executable(Path::new(&p)))
        .or_else(|| executable(Path::new("claude")))
        .or_else(|| {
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
