//! A chat: Baude's stream-json on stdin and stdout, pi's RPC on its pipes. One task owns the chat's state and takes
//! each thing that happens in turn (Event): Baude's messages, pi's records, the server's count in flight, the boot's
//! end. pi starts with the first message (or a question that needs it), and stops with this.

use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Child,
    sync::{mpsc, watch},
};

use crate::agentmsg::{
    input::{ControlRequest, Incoming, PermissionAnswer, UserBlock, UserContent},
    out::{
        Answer, Applied, AssistantMessage, Block, CanUseTool, ContextUsage, ControlResponse, Delta, Line, MessageHead,
        ModelInfo, Out, RpcId, StreamEvent, System, ToolContent, ToolInput, ToolResults, TurnResult, Usage,
    },
};

use super::{
    Args, ExtensionFiles,
    count::{IMAGE_CHARS, Tally, parts_chars},
    model::{self, CONTEXT, Kind, Model, SMALL_WINDOW},
    pi::{
        self, Command, Compaction, Image, McpConfig, McpFile, McpServer, Messages, ModelsFile,
        Notice, PiContextUsage, PiMcpServer, PiUsage, Record, RewindTo, Sent, SessionStats,
        SettingsFile, StreamPart, UuidOf, Verdict,
    },
    serve::InFlight,
    tools,
};
use crate::{mlxserver, models, providers};

/// s an MCP tool's call may take (one of Meta's waits on a model loaded, or on the user's answer).
const MCP_TIMEOUT: u64 = 900;
/// Between looks at the server's count of this chat's request in flight, through a turn.
const FLIGHT_EVERY: Duration = Duration::from_millis(500);

fn say(text: &str) {
    eprintln!("{text}");
}

fn new_id(prefix: &str) -> String {
    format!(
        "{prefix}{}",
        &uuid::Uuid::new_v4().simple().to_string()[..24]
    )
}

enum Event {
    In(Incoming),
    InClosed,
    Stop,
    Booted(Result<Booted, String>),
    Pi(Record),
    PiClosed,
    Flight(InFlight),
}

struct Booted {
    model: Option<Model>,
    window: i64,
    route: String,
}

/// What a pi command's response is for.
enum Pending {
    /// A message: an error ends the turn.
    Accepted,
    /// revert.ts's /baude-uuid: the message sent once pi's taken it.
    Then(Command),
    Recount,
    /// get_context_usage's answer.
    Usage(String),
}

enum Queued {
    Prompt {
        text: String,
        images: Vec<Image>,
        uuid: Option<String>,
    },
    Rewind {
        rid: String,
        uuid: Option<String>,
        index: Option<i64>,
        count: Option<i64>,
    },
}

struct Turn {
    start: Instant,
    text: String,
    messages: u64,
    error: Option<String>,
    usage: PiUsage,
}

/// A permission question put to Baude: pi's dialog it answers, what pi asked with, Claude's tool name.
struct Asked {
    dialog: String,
    /// (a tool call's input as pi gave it: any JSON, each tool's own shape)
    was: Value,
    name: String,
}

impl Asked {
    fn respond(self, answer: PermissionAnswer, stdin: &mpsc::UnboundedSender<Vec<u8>>) {
        let verdict = self.verdict(answer);
        write_dialog(stdin, self.dialog, Some(verdict));
    }

    fn verdict(&self, answer: PermissionAnswer) -> Verdict {
        if answer.behavior == "allow" {
            Verdict::Allow {
                input: Some(tools::from_claude(
                    &self.name,
                    answer.updated_input.as_ref(),
                    &self.was,
                )),
            }
        } else {
            Verdict::Deny {
                message: answer
                    .message
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| "The user said no to this.".into()),
            }
        }
    }
}

#[test]
fn restricted_denial_gives_pi_only_the_host_message() {
    let asked = Asked { dialog: "d1".into(), name: "Bash".into(), was: serde_json::json!({}) };
    let msg = crate::sessions::member_denial(&serde_json::json!("p1"));
    let Incoming::ControlResponse { response } = serde_json::from_value(msg).unwrap() else { panic!() };
    assert_eq!(response.request_id, "p1");
    assert_eq!(response.subtype, "success");
    let (to_pi, mut input) = mpsc::unbounded_channel();
    asked.respond(response.response.unwrap(), &to_pi);
    let line = input.try_recv().unwrap();
    assert!(line.ends_with(b"\n"));
    assert!(!String::from_utf8_lossy(&line).contains("member supplied text"));
    let written: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(written["type"], "extension_ui_response");
    assert_eq!(written["id"], "d1");
    assert_eq!(
        serde_json::from_str::<Value>(written["value"].as_str().unwrap()).unwrap(),
        serde_json::json!({"behavior":"deny","message":"Permission to use this tool was declined."})
    );
}

/// ask.ts's dialog answered (or another's cancelled: None).
fn write_dialog(stdin: &mpsc::UnboundedSender<Vec<u8>>, dialog: String, verdict: Option<Verdict>) {
    let command = Command::ExtensionUiResponse {
        id: dialog,
        value: verdict
            .as_ref()
            .map(|v| serde_json::to_string(v).unwrap_or_default()),
        cancelled: verdict.is_none().then_some(true),
    };
    let mut line = serde_json::to_vec(&Sent {
        command: &command,
        id: None,
    })
    .unwrap_or_default();
    line.push(b'\n');
    let _ = stdin.send(line);
}

struct Pi {
    stdin: Option<mpsc::UnboundedSender<Vec<u8>>>,
    child: Child,
    agent_dir: PathBuf,
}

#[derive(PartialEq, Eq)]
enum Phase {
    Idle,
    Starting,
    Ready,
}

fn usage_of(u: &PiUsage) -> Usage {
    Usage {
        input_tokens: Some(u.input),
        output_tokens: Some(u.output),
        cache_read_input_tokens: Some(u.cache_read),
        cache_creation_input_tokens: Some(u.cache_write),
    }
}

fn result_text(parts: &[pi::Part]) -> String {
    parts
        .iter()
        .map(|p| {
            if p.kind == "text" {
                p.text.clone().unwrap_or_default()
            } else {
                format!(
                    "[{}]",
                    if p.kind.is_empty() {
                        "content"
                    } else {
                        &p.kind
                    }
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

struct Chat {
    args: Args,
    model: Model,
    window: i64,
    session_id: String,
    cwd: String,
    mode: String,
    thinking: &'static str,
    relay: bool,
    out: mpsc::UnboundedSender<Line>,
    events: mpsc::UnboundedSender<Event>,
    phase: Phase,
    failed: Option<String>,
    pi: Option<Pi>,
    route: String,
    next_id: u64,
    pending: HashMap<String, Pending>,
    asks: HashMap<String, Asked>,
    queue: Vec<Queued>,
    after_ready: Vec<String>,
    turn: Option<Turn>,
    turn_on: watch::Sender<bool>,
    rewinds: HashMap<Option<String>, String>,
    tally: Tally,
    mid: Option<String>,
}

fn permission_mode(said: Option<&str>) -> String {
    match said {
        None | Some("manual") => "default".into(),
        Some(m) => m.into(),
    }
}

/// Run a chat till Baude closes stdin (or SIGTERM).
pub(crate) async fn run(args: Args) -> std::io::Result<()> {
    let asked = args.model.clone().unwrap_or_default();
    let model = tokio::task::spawn_blocking(move || Model::find(&asked))
        .await
        .map_err(std::io::Error::other)?;
    let (out, mut out_rx) = mpsc::unbounded_channel::<Line>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(o) = out_rx.recv().await {
            let mut line = serde_json::to_vec(&o).unwrap_or_default();
            line.push(b'\n');
            if stdout.write_all(&line).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });
    let (events, mut rx) = mpsc::unbounded_channel();
    {
        let events = events.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(tokio::io::stdin()).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Ok(msg) = serde_json::from_str::<Incoming>(line) {
                    let _ = events.send(Event::In(msg));
                }
            }
            let _ = events.send(Event::InClosed);
        });
    }
    {
        let events = events.clone();
        if let Ok(mut term) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::spawn(async move {
                term.recv().await;
                let _ = events.send(Event::Stop);
            });
        }
    }
    let window = model.window();
    let thinking = model::level(&model, args.effort.as_deref());
    let mut chat = Chat {
        session_id: args
            .resume
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        cwd: std::env::var("BAUDE_TOOLS_CWD")
            .ok()
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_default()
                    .display()
                    .to_string()
            }),
        mode: permission_mode(args.permission_mode.as_deref()),
        relay: std::env::var("BAUDE_PI_RELAY").is_ok_and(|v| v == "1"),
        thinking,
        window,
        model,
        args,
        out,
        events,
        phase: Phase::Idle,
        failed: None,
        pi: None,
        route: String::new(),
        next_id: 1,
        pending: HashMap::new(),
        asks: HashMap::new(),
        queue: Vec::new(),
        after_ready: Vec::new(),
        turn: None,
        turn_on: watch::channel(false).0,
        rewinds: HashMap::new(),
        tally: Tally::default(),
        mid: None,
    };
    while let Some(ev) = rx.recv().await {
        match ev {
            Event::In(msg) => chat.handle(msg),
            Event::InClosed | Event::Stop => break,
            Event::Booted(b) => chat.booted(b),
            Event::Pi(r) => chat.on_pi(r),
            Event::PiClosed => chat.pi_closed(),
            Event::Flight(f) => chat.flight(f),
        }
    }
    chat.stop(&mut rx).await;
    drop(chat);
    let _ = writer.await;
    Ok(())
}

impl Chat {
    /// out written on stdout: with its session's id, but for a control message.
    fn emit(&self, out: Out) {
        let control = matches!(out, Out::ControlRequest { .. } | Out::ControlResponse { .. });
        let session_id = (!control).then(|| self.session_id.clone());
        let _ = self.out.send(Line { session_id, out });
    }

    fn reply(&self, request_id: String, response: Answer) {
        self.emit(Out::ControlResponse {
            response: ControlResponse::Success { request_id: Some(RpcId::Text(request_id)), response },
        });
    }

    fn system(&self, kind: System) {
        self.emit(Out::System(kind));
    }

    fn stream(&self, event: StreamEvent) {
        self.emit(Out::StreamEvent { event });
    }

    fn ready(&self) -> bool {
        self.phase == Phase::Ready && self.failed.is_none()
    }

    // ---- Baude's messages

    fn handle(&mut self, msg: Incoming) {
        match msg {
            Incoming::ControlRequest {
                request_id: rid,
                request,
            } => self.control(rid, request),
            Incoming::ControlResponse { response } => {
                let answer = (response.subtype == "success")
                    .then_some(response.response)
                    .flatten();
                self.on_permission(
                    &response.request_id,
                    answer.unwrap_or(PermissionAnswer {
                        behavior: "deny".into(),
                        updated_input: None,
                        message: Some("Permission denied".into()),
                    }),
                );
            }
            Incoming::User { message, uuid } => {
                let (text, mut images) = match message.content {
                    UserContent::Text(t) => (t, Vec::new()),
                    UserContent::Blocks(blocks) => {
                        let mut texts = Vec::new();
                        let mut images = Vec::new();
                        for b in blocks {
                            match b {
                                UserBlock::Text { text } => texts.push(text),
                                UserBlock::Image { source } if source.kind == "base64" => images
                                    .push(Image {
                                        kind: "image",
                                        data: source.data,
                                        mime_type: source.media_type,
                                    }),
                                _ => {}
                            }
                        }
                        if !images.is_empty() && !self.model.sees_images() {
                            texts.push(format!(
                                "[{} image(s) {} can't see]",
                                images.len(),
                                self.model.display_name
                            ));
                            images.clear();
                        }
                        (texts.join("\n"), images)
                    }
                };
                images.shrink_to_fit();
                self.prompt(text, images, uuid, true);
            }
            Incoming::Other => {}
        }
    }

    fn control(&mut self, rid: String, request: ControlRequest) {
        match request {
            ControlRequest::Initialize => {
                self.reply(
                    rid,
                    Answer::Initialize {
                        commands: [],
                        current_permission_mode: self.mode.clone(),
                        applied: None,
                        models: Some(vec![ModelInfo {
                            value: self.model.value.clone(),
                            resolved_model: self.model.repo.clone(),
                            display_name: self.model.display_name.clone(),
                        }]),
                    },
                );
                let asked = self.args.tools.as_deref().unwrap_or("Read,Bash,Edit,Write");
                self.system(System::Init {
                    session_id: None,
                    cwd: Some(self.cwd.clone()),
                    model: self.model.display_name.clone(),
                    tools: Some(asked.split(',').filter_map(|t| tools::claude_tool(t.trim())).collect()),
                    permission_mode: Some(self.mode.clone()),
                });
            }
            ControlRequest::GetContextUsage => {
                if self.ready() {
                    self.send(Command::GetSessionStats, Some(Pending::Usage(rid)));
                } else if self.model.kind == Kind::Served(providers::Served::Ollama)
                    && self.args.system_prompt.is_some()
                    && self.phase != Phase::Ready
                {
                    // (Meta's: its first message is next, made to fit the window Ollama loads it with)
                    self.after_ready.push(rid);
                    self.start();
                } else {
                    self.reply_usage(rid, None);
                }
            }
            ControlRequest::GetSettings => self.reply(
                rid,
                Answer::Settings {
                    applied: Applied {
                        fast_mode: None,
                        model: Some(self.model.value.clone()),
                        effort: self.model.thinking.then(|| self.thinking.to_owned()),
                    },
                },
            ),
            ControlRequest::ApplyFlagSettings { settings } => {
                if let Some(effort) = settings.effort_level {
                    self.thinking = model::level(&self.model, effort.as_deref());
                    if self.ready() {
                        self.send(
                            Command::SetThinkingLevel {
                                level: self.thinking,
                            },
                            None,
                        );
                    }
                }
                self.reply(rid, Answer::Empty {});
            }
            ControlRequest::SetPermissionMode { mode } => {
                if let Some(m) = mode.filter(|m| !m.is_empty()) {
                    self.mode = m;
                }
                self.reply(rid, Answer::Empty {});
                self.system(System::Status {
                    status: None,
                    compact_result: None,
                    permission_mode: Some(self.mode.clone()),
                });
            }
            ControlRequest::RewindConversation {
                target_message_uuid,
                baude_prompt_index,
                baude_prompt_count,
            } if self.args.keep_session => {
                self.rewind(
                    rid,
                    target_message_uuid,
                    baude_prompt_index,
                    baude_prompt_count,
                );
            }
            ControlRequest::Interrupt => {
                self.deny_all("Interrupted by the user");
                if self.ready() {
                    self.send(Command::Abort, None);
                }
                self.reply(rid, Answer::Empty {});
            }
            _ => self.reply(rid, Answer::Empty {}),
        }
    }

    fn reply_usage(&self, rid: String, u: Option<PiContextUsage>) {
        let used = self.tally.used(u);
        let size = u
            .and_then(|u| u.context_window)
            .filter(|w| *w != 0)
            .unwrap_or(self.window);
        self.reply(rid, Answer::Usage(ContextUsage::of(used, size)));
    }

    // ---- starting

    fn start(&mut self) {
        if self.phase != Phase::Idle {
            return;
        }
        self.phase = Phase::Starting;
        let model = self.model.clone();
        let window = self.window;
        let events = self.events.clone();
        tokio::spawn(async move {
            let booted = tokio::task::spawn_blocking(move || boot(model, window))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = events.send(Event::Booted(booted));
        });
    }

    fn booted(&mut self, booted: Result<Booted, String>) {
        match booted {
            Ok(b) => {
                if let Some(m) = b.model {
                    self.model = m;
                }
                self.window = b.window;
                self.route = b.route;
                if let Err(e) = self.spawn_pi() {
                    self.failed = Some(e);
                }
            }
            Err(e) => self.failed = Some(e),
        }
        self.phase = Phase::Ready;
        for q in std::mem::take(&mut self.queue) {
            match q {
                Queued::Prompt { text, images, uuid } => self.prompt(text, images, uuid, false),
                Queued::Rewind {
                    rid,
                    uuid,
                    index,
                    count,
                } => self.rewind(rid, uuid, index, count),
            }
        }
        for rid in std::mem::take(&mut self.after_ready) {
            self.reply_usage(rid, None);
        }
    }

    fn spawn_pi(&mut self) -> Result<(), String> {
        let home = models::pi_dir();
        if !models::pi_installed() {
            return Err(format!(
                "pi isn't installed (npm install @earendil-works/pi-coding-agent, in {})",
                home.display()
            ));
        }
        let os = |e: std::io::Error| e.to_string();
        let agent_dir =
            std::env::temp_dir().join(format!("baude-pi-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&agent_dir).map_err(os)?;
        let ext = ExtensionFiles::write(&agent_dir).map_err(os)?;
        let (provider, config) = model::provider_config(&self.model, self.window, &self.route);
        let write = |name: &str, v: &dyn erased::Json| -> Result<(), String> {
            std::fs::write(agent_dir.join(name), v.json()).map_err(os)
        };
        write(
            "models.json",
            &ModelsFile {
                providers: [(provider.clone(), config)].into(),
            },
        )?;
        if self.window < CONTEXT {
            // (a small window: pi summarises once three quarters of it's used, keeping a quarter as it is, so
            // what's left after is well under where it summarises again)
            write(
                "settings.json",
                &SettingsFile {
                    compaction: Compaction {
                        reserve_tokens: model::out_room(self.model.thinking, self.window)
                            .max(self.window / 4),
                        keep_recent_tokens: self.window / 4,
                    },
                },
            )?;
        }
        let node = which::which("node")
            .ok()
            .or_else(|| {
                [
                    crate::state::home().join(".local/node/bin/node"),
                    PathBuf::from("/opt/homebrew/bin/node"),
                ]
                .into_iter()
                .find(|p| models::executable(p))
            })
            .ok_or("node isn't installed")?;
        // (run on another host as an agent: a folder of the run's own, a copy of the chat's host's to read from;
        // what pi adds to it is sent there as it's added: session.ts)
        let sessions = std::env::var_os("BAUDE_PI_SESSIONS")
            .filter(|s| !s.is_empty())
            .map_or_else(|| home.join("sessions"), PathBuf::from);
        std::fs::create_dir_all(&sessions).map_err(os)?;
        let pi_path =
            std::fs::canonicalize(models::pi_path()).unwrap_or_else(|_| models::pi_path());
        let mut args: Vec<String> = vec![
            pi_path.display().to_string(),
            "--mode".into(),
            "rpc".into(),
            "--provider".into(),
            provider,
            "--model".into(),
            self.model.repo.clone(),
        ];
        if self.args.keep_session {
            args.extend(["--session-dir".into(), sessions.display().to_string()]);
            args.extend(["--session-id".into(), self.session_id.clone()]);
        } else {
            args.push("--no-session".into());
        }
        args.extend([
            "--thinking".into(),
            self.thinking.into(),
            "--no-extensions".into(),
        ]);
        args.extend([
            "-e".into(),
            ext.ask.display().to_string(),
            "-e".into(),
            ext.revert.display().to_string(),
        ]);
        args.extend(
            [
                "--no-skills",
                "--no-prompt-templates",
                "--no-themes",
                "--no-approve",
                "--offline",
            ]
            .map(String::from),
        );
        if self.relay && self.args.keep_session {
            args.extend(["-e".into(), ext.session.display().to_string()]);
        }
        let servers = if self.model.tools {
            self.mcp_servers()
        } else {
            Default::default()
        };
        if servers.is_empty() {
            args.push("--no-mcp".into());
        } else {
            // (pi's own MCP support, its tools declared to the model as they are, not through codemode)
            let file = McpFile {
                servers: servers
                    .iter()
                    .map(|(n, s)| {
                        (
                            n.clone(),
                            PiMcpServer {
                                server: s.clone(),
                                exposure: "direct",
                                timeout: MCP_TIMEOUT,
                            },
                        )
                    })
                    .collect(),
            };
            write("mcp.json", &file)?;
            args.extend(["-e".into(), "builtin:mcp".into()]);
        }
        let tools = if self.model.tools {
            self.pi_tools(&servers)
        } else {
            Some(Vec::new())
        };
        if !self.model.tools {
            say(&format!(
                "{} can't call tools: it only talks here",
                self.model.display_name
            ));
        }
        match tools {
            Some(t) if t.is_empty() => args.push("--no-tools".into()),
            Some(t) => args.extend(["--tools".into(), t.join(",")]),
            None => {}
        }
        if let Some(system) = &self.args.system_prompt {
            // (the caller's instructions, all of them: no AGENTS.md or CLAUDE.md added)
            std::fs::write(agent_dir.join("system.md"), system).map_err(os)?;
            args.extend([
                "--system-prompt".into(),
                agent_dir.join("system.md").display().to_string(),
                "--no-context-files".into(),
            ]);
        } else {
            let mut told = format!(
                "The user's project is {}, the working folder: the files they mention are there, not in pi's own \
                 documentation.",
                self.cwd
            );
            if let Some(more) = self.args.append_prompt.as_deref().filter(|a| !a.is_empty()) {
                told.push_str("\n\n");
                told.push_str(more);
            }
            args.extend(["--append-system-prompt".into(), told]);
        }
        std::fs::create_dir_all(home.join("logs")).map_err(os)?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(home.join("logs/pi.log"))
            .map_err(os)?;
        let mut child = tokio::process::Command::new(node)
            .args(&args)
            .env("PI_CODING_AGENT_DIR", &agent_dir)
            .env("PI_OFFLINE", "1")
            .env("PI_SKIP_VERSION_CHECK", "1")
            .env("PI_TELEMETRY", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .map_err(os)?;
        let mut stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (tx, mut lines) = mpsc::unbounded_channel::<Vec<u8>>();
        tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                if stdin.write_all(&line).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let events = self.events.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let text = line.trim_ascii();
                if text.is_empty() {
                    continue;
                }
                match serde_json::from_slice::<Record>(text) {
                    Ok(r) => {
                        let _ = events.send(Event::Pi(r));
                    }
                    Err(e) if serde_json::from_slice::<Value>(text).is_ok() => {
                        // (one odd record shouldn't end the chat)
                        say(&format!("pi-claude: {e}"));
                    }
                    Err(_) => {}
                }
            }
            let _ = events.send(Event::PiClosed);
        });
        self.pi = Some(Pi {
            stdin: Some(tx),
            child,
            agent_dir,
        });
        if self.model.kind == Kind::Mlx && !self.route.is_empty() {
            self.watch_flight();
        }
        if self.args.resume.is_some() {
            // (taken up again: where pi's count of it starts)
            self.recount();
        }
        Ok(())
    }

    /// --mcp-config's stdio servers, from its JSON or the file it names.
    fn mcp_servers(&self) -> std::collections::BTreeMap<String, McpServer> {
        let Some(raw) = self.args.mcp_config.as_deref() else {
            return Default::default();
        };
        let cfg = if raw.trim_start().starts_with('{') {
            serde_json::from_str::<McpConfig>(raw).ok()
        } else {
            std::fs::read(raw)
                .ok()
                .and_then(|b| serde_json::from_slice::<McpConfig>(&b).ok())
        };
        let Some(cfg) = cfg else {
            say("pi-claude: --mcp-config isn't JSON, nor a file of it");
            return Default::default();
        };
        cfg.servers
            .into_iter()
            .filter(|(_, s)| s.command.as_deref().is_some_and(|c| !c.is_empty()))
            .collect()
    }

    /// --tools as pi's (None: pi's own), with each MCP server's (mcp__<server>__*).
    fn pi_tools(
        &self,
        servers: &std::collections::BTreeMap<String, McpServer>,
    ) -> Option<Vec<String>> {
        let asked = self.args.tools.as_deref()?;
        let mut names: Vec<String> = Vec::new();
        let more = servers.keys().map(|s| format!("mcp__{s}__*"));
        for n in asked
            .split(',')
            .filter_map(|t| tools::pi_tool(t.trim()))
            .map(String::from)
            .chain(more)
        {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        Some(names)
    }

    /// Through a turn, MLX's server's count of the request in flight (said to Baude as it's known: what the window
    /// holds once the server's read it, the bar not standing still through a long read).
    fn watch_flight(&self) {
        let events = self.events.clone();
        let mut on = self.turn_on.subscribe();
        let url = format!(
            "http://127.0.0.1:{}/baude/flight?chat={}",
            models::mlx_port(),
            std::process::id()
        );
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(FLIGHT_EVERY).await;
                if events.is_closed() {
                    break;
                }
                if !*on.borrow_and_update() {
                    if on.changed().await.is_err() {
                        break;
                    }
                    continue;
                }
                let url = url.clone();
                let f = tokio::task::spawn_blocking(move || in_flight(&url))
                    .await
                    .ok()
                    .flatten();
                if let Some(f) = f
                    && events.send(Event::Flight(f)).is_err()
                {
                    break;
                }
            }
        });
    }

    fn flight(&mut self, f: InFlight) {
        if self.turn.is_none() || self.tally.compacting {
            return;
        }
        if let Some(n) = f.prompt_tokens.and_then(|n| self.tally.flight(n, f.sure)) {
            self.system(System::BaudeContext {
                usage: ContextUsage::of(n, CONTEXT),
            });
        }
    }

    // ---- talking to pi

    fn write(&self, line: Vec<u8>) {
        if let Some(tx) = self.pi.as_ref().and_then(|p| p.stdin.as_ref()) {
            let _ = tx.send(line);
        }
    }

    fn send(&mut self, command: Command, pending: Option<Pending>) {
        let id = format!("b{}", self.next_id);
        self.next_id += 1;
        if let Some(p) = pending {
            self.pending.insert(id.clone(), p);
        }
        let mut line = serde_json::to_vec(&Sent {
            command: &command,
            id: Some(id),
        })
        .unwrap_or_default();
        line.push(b'\n');
        self.write(line);
    }

    fn answer(&self, dialog: String, verdict: Option<Verdict>) {
        if let Some(tx) = self.pi.as_ref().and_then(|pi| pi.stdin.as_ref()) {
            write_dialog(tx, dialog, verdict);
        }
    }

    fn prompt(&mut self, text: String, images: Vec<Image>, uuid: Option<String>, again: bool) {
        if again
            && self.failed.is_some()
            && self.model.kind != Kind::Mlx
            && self.pi.is_none()
            && self.turn.is_none()
        {
            // (its server wasn't there, or the model wouldn't load: tried again with this message)
            self.failed = None;
            self.phase = Phase::Idle;
        }
        if self.phase != Phase::Ready {
            self.queue.push(Queued::Prompt { text, images, uuid });
            self.start();
            return;
        }
        let busy = self.turn.is_some();
        if !busy {
            self.turn = Some(Turn {
                start: Instant::now(),
                text: String::new(),
                messages: 0,
                error: None,
                usage: PiUsage::default(),
            });
            self.turn_on.send_replace(true);
        }
        if let Some(failed) = self.failed.clone() {
            if let Some(t) = &mut self.turn {
                t.error = Some(failed);
            }
            self.end_turn();
            return;
        }
        self.tally
            .sent_message(text.chars().count() as i64 + IMAGE_CHARS * images.len() as i64);
        let command = Command::Prompt {
            message: text.clone(),
            images,
            // (sent at the turn: taken into it once its tools' calls are done, before the model's next reply)
            streaming_behavior: busy.then_some("steer"),
        };
        match uuid {
            Some(uuid) => {
                // (kept on the message as pi saves it, matched by its text: what a revert names, revert.ts; the
                // message sent once pi's taken it)
                let said = serde_json::to_string(&UuidOf {
                    uuid: &uuid,
                    text: &text,
                })
                .unwrap_or_default();
                let mark = Command::Prompt {
                    message: format!("/baude-uuid {said}"),
                    images: Vec::new(),
                    streaming_behavior: None,
                };
                self.send(mark, Some(Pending::Then(command)));
            }
            None => self.send(command, Some(Pending::Accepted)),
        }
    }

    /// rewind_conversation, as claude's: pi's session moved back to before the message of yours with this uuid (or
    /// the index-th of yours, for one saved before revert.ts), a turn at it stopped and what was to follow dropped.
    /// Answered once revert.ts says it's done.
    fn rewind(
        &mut self,
        rid: String,
        uuid: Option<String>,
        index: Option<i64>,
        count: Option<i64>,
    ) {
        if self.phase != Phase::Ready {
            // (not started yet: pi's taken the session up first)
            self.queue.push(Queued::Rewind {
                rid,
                uuid,
                index,
                count,
            });
            self.start();
            return;
        }
        if self.failed.is_some() || self.pi.is_none() {
            let error = self
                .failed
                .clone()
                .unwrap_or_else(|| "pi isn't running".into());
            return self.reply(
                rid,
                Answer::Rewound {
                    rewound: false,
                    error: Some(error),
                },
            );
        }
        self.deny_all("The user reverted this");
        self.tally.forget();
        let to = serde_json::to_string(&RewindTo {
            uuid: uuid.as_deref(),
            index,
            count,
        })
        .unwrap_or_default();
        self.rewinds.insert(uuid, rid);
        self.send(Command::ClearQueue, None);
        self.send(
            Command::Prompt {
                message: format!("/baude-rewind {to}"),
                images: Vec::new(),
                streaming_behavior: None,
            },
            None,
        );
    }

    fn rewound(&mut self, uuid: Option<String>, ok: bool, why: Option<String>) {
        let rid = self.rewinds.remove(&uuid);
        self.recount();
        if let Some(rid) = rid {
            let error = (!ok).then(|| why.unwrap_or_else(|| "pi wouldn't revert".into()));
            self.reply(rid, Answer::Rewound { rewound: ok, error });
        }
    }

    fn recount(&mut self) {
        self.send(Command::GetMessages, Some(Pending::Recount));
    }

    fn pi_closed(&mut self) {
        if self.turn.is_some() {
            let log = models::pi_dir().join("logs/pi.log");
            if let Some(t) = &mut self.turn {
                t.error = Some(format!("pi stopped (see {})", mlxserver::tilde(&log)));
            }
            self.end_turn();
        }
        self.failed = Some("pi stopped".into());
    }

    fn on_pi(&mut self, r: Record) {
        match r {
            Record::Response {
                id,
                success,
                error,
                data,
            } => {
                let Some(p) = id.and_then(|id| self.pending.remove(&id)) else {
                    return;
                };
                match p {
                    Pending::Accepted => {
                        if !success && let Some(t) = &mut self.turn {
                            t.error =
                                Some(error.unwrap_or_else(|| "pi didn't take the message".into()));
                            self.end_turn();
                        }
                    }
                    Pending::Then(command) => self.send(command, Some(Pending::Accepted)),
                    Pending::Recount => {
                        let msgs: Messages = data
                            .and_then(|d| serde_json::from_value(d).ok())
                            .unwrap_or_default();
                        self.tally.recount(&msgs.messages);
                    }
                    Pending::Usage(rid) => {
                        let stats: SessionStats = data
                            .and_then(|d| serde_json::from_value(d).ok())
                            .unwrap_or_default();
                        self.reply_usage(rid, stats.context_usage);
                    }
                }
            }
            Record::MessageStart { message } if message.role == "assistant" => {
                let mid = new_id("msg_");
                self.mid = Some(mid.clone());
                self.stream(StreamEvent::MessageStart {
                    message: MessageHead {
                        id: mid,
                        model: Some(self.model.repo.clone()),
                        role: Some("assistant"),
                        content: Some([]),
                    },
                });
            }
            Record::MessageUpdate { event: Some(part) } => {
                let event = match part {
                    StreamPart::TextStart { index } => StreamEvent::ContentBlockStart {
                        index: index as u64,
                        content_block: Block::Text {
                            text: String::new(),
                        },
                    },
                    StreamPart::TextDelta { index, delta } => StreamEvent::ContentBlockDelta {
                        index: index as u64,
                        delta: Delta::TextDelta { text: delta },
                    },
                    StreamPart::ThinkingStart { index } => StreamEvent::ContentBlockStart {
                        index: index as u64,
                        content_block: Block::Thinking {
                            thinking: String::new(),
                            signature: Some(String::new()),
                        },
                    },
                    StreamPart::ThinkingDelta { index, delta } => StreamEvent::ContentBlockDelta {
                        index: index as u64,
                        delta: Delta::ThinkingDelta { thinking: delta },
                    },
                    StreamPart::TextEnd { index } | StreamPart::ThinkingEnd { index } => {
                        StreamEvent::ContentBlockStop { index: index as u64 }
                    }
                    StreamPart::Other => return,
                };
                self.stream(event);
            }
            Record::MessageEnd { message } if message.role == "assistant" => {
                self.tally.measured(&message);
                self.assistant_done(&message);
            }
            Record::ToolExecutionEnd {
                tool_call_id,
                result,
                is_error,
            } => {
                let parts = result.map(|r| r.content).unwrap_or_default();
                self.tally.tool_result(parts_chars(&parts));
                self.emit(Out::User {
                    parent_tool_use_id: None,
                    message: ToolResults {
                        role: "user",
                        content: vec![Block::ToolResult {
                            tool_use_id: tool_call_id,
                            content: ToolContent::Text(result_text(&parts)),
                            is_error,
                        }],
                    },
                });
            }
            Record::ExtensionUiRequest(dialog) => self.on_dialog(dialog),
            Record::CompactionStart => self.tally.compaction_started(),
            Record::CompactionEnd { result } => {
                let done = result.is_some();
                self.tally
                    .compaction_ended(result.map(|r| r.estimated_tokens_after));
                if done {
                    self.system(System::CompactBoundary { compact_metadata: None });
                }
            }
            Record::AgentSettled => self.end_turn(),
            _ => {}
        }
    }

    fn assistant_done(&mut self, m: &pi::Message) {
        let mut content = Vec::new();
        if let pi::Content::Parts(parts) = &m.content {
            for c in parts {
                match c.kind.as_str() {
                    "text" => {
                        if let Some(t) = c.text.clone().filter(|t| !t.is_empty()) {
                            content.push(Block::Text { text: t });
                        }
                    }
                    "thinking" => {
                        if let Some(t) = c.thinking.clone().filter(|t| !t.is_empty()) {
                            content.push(Block::Thinking {
                                thinking: t,
                                signature: Some(String::new()),
                            });
                        }
                    }
                    "toolCall" => {
                        let (name, input) = tools::to_claude(
                            c.name.as_deref().unwrap_or(""),
                            c.arguments.as_ref().unwrap_or(&Value::Null),
                        );
                        content.push(Block::ToolUse {
                            id: c.id.clone(),
                            name,
                            input: ToolInput::Free(input),
                        });
                    }
                    _ => {}
                }
            }
        }
        if m.stop_reason.as_deref() == Some("error")
            && let Some(e) = m.error_message.clone().filter(|e| !e.is_empty())
        {
            content.push(Block::Text {
                text: format!("⚠ {e}"),
            });
            if let Some(t) = &mut self.turn {
                t.error = Some(e);
            }
        }
        if content.is_empty() {
            return;
        }
        let u = m.usage.unwrap_or_default();
        let text: String = content
            .iter()
            .filter_map(|c| match c {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        self.emit(Out::Assistant {
            parent_tool_use_id: None,
            message: AssistantMessage {
                id: Some(self.mid.clone().unwrap_or_else(|| new_id("msg_"))),
                model: Some(self.model.repo.clone()),
                role: "assistant",
                content,
                // (length: cut short, at MAX_OUT)
                stop_reason: Some(match m.stop_reason.as_deref() {
                    Some("length") => Some("max_tokens"),
                    Some("toolUse") => Some("tool_use"),
                    Some("stop") => Some("end_turn"),
                    _ => None,
                }),
                usage: Some(usage_of(&u)),
            },
        });
        if let Some(t) = &mut self.turn {
            t.messages += 1;
            if !text.is_empty() {
                t.text = text;
            }
            t.usage.input += u.input;
            t.usage.output += u.output;
            t.usage.cache_read += u.cache_read;
            t.usage.cache_write += u.cache_write;
        }
    }

    fn end_turn(&mut self) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        self.turn_on.send_replace(false);
        if let Some(e) = turn.error.as_ref().filter(|_| turn.text.is_empty()) {
            self.emit(Out::Assistant {
                parent_tool_use_id: None,
                message: AssistantMessage::of(
                    new_id("msg_"),
                    Some(self.model.repo.clone()),
                    vec![Block::Text { text: format!("⚠ {e}") }],
                ),
            });
        }
        let result = if turn.text.is_empty() {
            turn.error.clone().unwrap_or_default()
        } else {
            turn.text
        };
        self.emit(Out::Result(TurnResult {
            subtype: "success",
            is_error: turn.error.is_some(),
            result,
            num_turns: turn.messages.max(1),
            duration_ms: (turn.start.elapsed().as_millis() as u64).into(),
            total_cost_usd: Some(0),
            usage: usage_of(&turn.usage),
        }));
    }

    // ---- permission questions

    fn on_dialog(&mut self, d: pi::Dialog) {
        if d.method == "notify" {
            match d
                .message
                .as_deref()
                .and_then(|m| serde_json::from_str::<Notice>(m).ok())
            {
                // (revert.ts's answer)
                Some(Notice::Rewound { uuid, ok, why }) => self.rewound(uuid, ok, why),
                // (session.ts's: what pi's added to its session, for the chat's host)
                Some(Notice::PiSession {
                    header,
                    from,
                    entries,
                }) if self.relay => {
                    self.system(System::BaudePiSession {
                        header,
                        from,
                        entries,
                    });
                }
                _ => {}
            }
            return;
        }
        let ask = (d.method == "input")
            .then(|| {
                d.title
                    .as_deref()
                    .and_then(|t| serde_json::from_str::<pi::Ask>(t).ok())
            })
            .flatten()
            .filter(|a| a.baude == "can_use_tool");
        let Some(ask) = ask else {
            // (only ask.ts's are for Baude)
            if matches!(d.method.as_str(), "select" | "confirm" | "input" | "editor") {
                self.answer(d.id, None);
            }
            return;
        };
        let (name, input) = tools::to_claude(&ask.tool, &ask.input);
        if self.mode == "bypassPermissions" {
            return self.answer(d.id, Some(Verdict::Allow { input: None }));
        }
        let rid = new_id("req_");
        let was = if ask.input.is_object() {
            ask.input
        } else {
            Value::Object(Default::default())
        };
        self.asks.insert(
            rid.clone(),
            Asked {
                dialog: d.id,
                was,
                name: name.clone(),
            },
        );
        self.emit(Out::ControlRequest {
            request_id: Some(RpcId::Text(rid)),
            request: CanUseTool {
                subtype: "can_use_tool",
                tool_name: name,
                input: ToolInput::Free(input),
                tool_use_id: ask.id,
            },
        });
    }

    fn on_permission(&mut self, rid: &str, answer: PermissionAnswer) {
        let Some(asked) = self.asks.remove(rid) else {
            return;
        };
        if let Some(tx) = self.pi.as_ref().and_then(|pi| pi.stdin.as_ref()) {
            asked.respond(answer, tx);
        }
    }

    fn deny_all(&mut self, message: &str) {
        let rids: Vec<String> = self.asks.keys().cloned().collect();
        for rid in rids {
            self.on_permission(
                &rid,
                PermissionAnswer {
                    behavior: "deny".into(),
                    updated_input: None,
                    message: Some(message.into()),
                },
            );
        }
    }

    // ---- stopping

    /// This chat's count in the MLX server let go of, pi's stdin closed (it stops), what it said as it ended said on
    /// (session.ts's last notice, for the chat's host), and its folder removed.
    async fn stop(&mut self, rx: &mut mpsc::UnboundedReceiver<Event>) {
        if self.model.kind == Kind::Mlx {
            let _ = tokio::task::spawn_blocking(|| mlxserver::leave(None)).await;
        }
        let Some(mut pi) = self.pi.take() else {
            return;
        };
        pi.stdin = None;
        if tokio::time::timeout(Duration::from_secs(3), pi.child.wait())
            .await
            .is_err()
        {
            let _ = pi.child.kill().await;
        }
        let until = tokio::time::Instant::now() + Duration::from_secs(3);
        while let Ok(Some(ev)) = tokio::time::timeout_at(until, rx.recv()).await {
            match ev {
                Event::Pi(r) => self.on_pi(r),
                Event::PiClosed => break,
                _ => {}
            }
        }
        let _ = std::fs::remove_dir_all(&pi.agent_dir);
    }
}

/// The server's count of this chat's request in flight (None if none, or not known).
fn in_flight(url: &str) -> Option<InFlight> {
    providers::fetch::<Option<InFlight>>(url, None::<&()>, Duration::from_secs(2), None, None).ok()?
}

/// Is the MLX server's gate one that counts each chat's request in flight (/c/<pid>: a keeper from before that
/// doesn't): the route this chat's requests go by.
fn find_route() -> String {
    let pid = std::process::id();
    let url = format!(
        "http://127.0.0.1:{}/baude/flight?chat={pid}",
        models::mlx_port()
    );
    match providers::fetch::<Option<providers::Nothing>>(&url, None::<&()>, Duration::from_secs(2), None, None) {
        Ok(Some(_)) => format!("/c/{pid}"),
        _ => String::new(),
    }
}

fn fetch_text(e: &providers::Fetch) -> String {
    match e {
        providers::Fetch::Os(t) => t.clone(),
        providers::Fetch::Value => "its answer isn't JSON".into(),
    }
}

/// The model's server got ready (blocking): MLX's joined (started if it isn't running); a served one's asked again,
/// and Ollama's model loaded, its window the one it's loaded with.
fn boot(mut model: Model, window: i64) -> Result<Booted, String> {
    match model.kind {
        Kind::Mlx => {
            if model.gone {
                return Err(format!(
                    "{} isn't downloaded here now (its folder's gone, or not mounted)",
                    model.value
                ));
            }
            mlxserver::join(None, say, || false)?;
            Ok(Booted {
                model: None,
                window,
                route: find_route(),
            })
        }
        Kind::Served(_) => {
            let Some(r) = providers::resolve(&model.value, providers::TIMEOUT) else {
                return Err(format!("{} isn't a served model", model.value));
            };
            let mut window = r.window;
            if let Some(e) = &r.error {
                return Err(e.clone());
            }
            model.update(r);
            let s = model.served.clone().expect("served");
            if s.kind != providers::Served::Ollama {
                if window < SMALL_WINDOW {
                    // (another host's Ollama, mostly: its window as it said)
                    let (host, name) = providers::where_is(&s.provider);
                    let mut said = format!("{} has {} tokens at {name}", s.repo, thousands(window));
                    if let Some(h) = &host {
                        said.push_str(&format!(" on {h}"));
                    }
                    said.push_str(", too few for pi's instructions and tools: give it a longer context length");
                    if name == "Ollama" {
                        said.push_str(&format!(
                            " (Ollama's Settings on {}, or OLLAMA_CONTEXT_LENGTH there)",
                            host.as_deref().unwrap_or("its host")
                        ));
                    }
                    say(&said);
                }
                return Ok(Booted {
                    model: Some(model),
                    window,
                    route: String::new(),
                });
            }
            let loaded = |url: &str| providers::ollama_loaded(url, providers::TIMEOUT).get(&s.repo).copied().flatten();
            let mut now = loaded(&s.url);
            if now.is_none() {
                say(&format!("loading {} in Ollama…", s.repo));
                // (a request with no prompt loads it, and says so)
                /// What loads a model in Ollama: a generate with no prompt.
                #[derive(serde::Serialize)]
                struct Generate<'a> {
                    model: &'a str,
                    stream: bool,
                }
                providers::fetch::<providers::Nothing>(
                    &format!("{}/api/generate", s.url),
                    Some(&Generate { model: &s.repo, stream: false }),
                    Duration::from_secs(600),
                    None,
                    None,
                )
                .map_err(|e| format!("Ollama didn't load {}: {}", s.repo, fetch_text(&e)))?;
                now = loaded(&s.url);
            }
            if let Some(n) = now.filter(|n| *n > 0) {
                window = n;
            }
            if window < SMALL_WINDOW {
                say(&format!(
                    "{} has {} tokens in Ollama, too few for pi's instructions and tools: give Ollama a longer \
                     context length (its Settings, or OLLAMA_CONTEXT_LENGTH) and start it again",
                    s.repo,
                    thousands(window)
                ));
            }
            Ok(Booted {
                model: Some(model),
                window,
                route: String::new(),
            })
        }
    }
}

fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

mod erased {
    /// A file of pi's, as JSON.
    pub(super) trait Json {
        fn json(&self) -> Vec<u8>;
    }

    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> Vec<u8> {
            serde_json::to_vec(self).unwrap_or_default()
        }
    }
}
