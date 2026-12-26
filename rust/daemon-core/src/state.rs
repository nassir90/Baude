#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{Integer, types::{self as wire, ContextUsage}};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{agentmsg::out::RpcId, atomic, filelines::FileLines, given, transcriptline::{Content, Line}};

pub(crate) fn home() -> PathBuf {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .unwrap_or_default()
}

pub(crate) fn xdg(variable: &str, fallback: &str) -> PathBuf {
    if let Some(dir) = env::var_os(variable).filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        if matches!(
            fallback,
            ".local/share" | ".local/state" | ".config" | ".cache"
        ) {
            return env::var_os("LOCALAPPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(dirs::data_local_dir)
                .unwrap_or_else(home);
        }
    }
    home().join(fallback)
}

/// Where Baude's apps keep what's theirs (client_core::folders::data): on Windows too, where the daemon's own files are
/// elsewhere (xdg).
pub(crate) fn apps_data() -> PathBuf {
    env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map_or_else(|| home().join(".local/share"), PathBuf::from)
}

pub(crate) use baude_pipe::{own_dir, uid};

pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = env::var_os("BAUDE_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        return dir.into();
    }
    #[cfg(windows)]
    {
        return crate::platform::windows_baude_dir().join("run");
    }
    #[cfg(not(windows))]
    {
        if let Some(dir) = env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
            return PathBuf::from(dir).join("baude");
        }
        let dir = xdg("XDG_STATE_HOME", ".local/state").join("baude/run");
        if dir.join("host.sock.lock").as_os_str().len() <= 100 {
            dir
        } else {
            PathBuf::from(format!("/tmp/baude-{}", uid()))
        }
    }
}

pub(crate) fn state_home() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(dir) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(dir).join("baude/server");
        }
        return crate::platform::windows_baude_dir().join("server");
    }
    #[cfg(not(windows))]
    {
        xdg("XDG_DATA_HOME", ".local/share").join("baude/server")
    }
}

pub(crate) fn mkdir(path: &Path) -> io::Result<()> {
    crate::platform::mkdir_mode(path, true, 0o700)
}

/// Format an OS error, optionally including the path it occurred on.
pub(crate) fn os_text(error: &io::Error, path: Option<&Path>) -> String {
    match path {
        Some(path) => format!("{error}: {}", path.display()),
        None => error.to_string(),
    }
}

/// Attach a path to an io::Error, keeping its ErrorKind.
pub(crate) fn os_error(error: io::Error, path: &Path) -> io::Error {
    io::Error::new(error.kind(), os_text(&error, Some(path)))
}

pub(crate) fn own_socket(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let folder = fs::symlink_metadata(dir).map_err(|e| os_error(e, dir))?;
        let socket = fs::symlink_metadata(path).map_err(|e| os_error(e, path))?;
        if !folder.is_dir()
            || folder.uid() != uid()
            || folder.mode() & 0o022 != 0
            || !socket.file_type().is_socket()
            || socket.uid() != uid()
        {
            return Err(io::Error::other(format!(
                "{} isn't this user's own: not connected to",
                path.display()
            )));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// How long a stopping host gives its agents to go, its whole stop, before it kills them.
pub(crate) const GRACE_S: u64 = 10;

/// Where installers put commands, put after PATH's own: a host started by
/// launchd or over ssh has a short PATH.
pub fn widened_path() -> Option<std::ffi::OsString> {
    #[cfg(unix)]
    const BIN_FOLDERS: &[&str] = &[
        "~/.local/bin",
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "~/.npm-global/bin",
        "~/.bun/bin",
        "/snap/bin",
    ];
    #[cfg(windows)]
    const BIN_FOLDERS: &[&str] = &["~/.local/bin", "~/.bun/bin", "~/.cargo/bin"];
    let path = env::var_os("PATH").unwrap_or_default();
    let have: Vec<PathBuf> = env::split_paths(&path)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut candidates: Vec<PathBuf> = BIN_FOLDERS
        .iter()
        .map(|f| {
            f.strip_prefix("~/")
                .map_or_else(|| PathBuf::from(f), |rest| home().join(rest))
        })
        .collect();
    #[cfg(windows)]
    {
        if let Some(app_data) = env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            candidates.push(PathBuf::from(app_data).join("npm"));
        }
        if let Some(local) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            candidates.push(PathBuf::from(local).join("Programs"));
        }
    }
    let more: Vec<PathBuf> = candidates
        .into_iter()
        .filter(|d| !have.contains(d) && d.is_dir())
        .collect();
    if more.is_empty() {
        return None;
    }
    env::join_paths(have.into_iter().chain(more)).ok()
}

pub(crate) fn lock(dir: &Path, host: &str) -> io::Result<File> {
    mkdir(dir)?;
    let name: String = host
        .split('.')
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_.-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    let name = if name.is_empty() { "host" } else { &name };
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    let mut file = opts.open(dir.join(format!("host-{name}.lock")))?;
    // One stopping gives its agents GRACE_S to go before it lets go of the lock: waited for, and a little more.
    let wait = if dir.join(".stopping").exists() {
        Duration::from_secs(GRACE_S + 10)
    } else {
        Duration::from_millis(500)
    };
    let deadline = std::time::Instant::now() + wait;
    // flock (std's File::try_lock), held by the returned file until the host exits; one stopping is waited for.
    while let Err(error) = file.try_lock() {
        if !matches!(error, fs::TryLockError::WouldBlock) || std::time::Instant::now() > deadline {
            return Err(io::Error::other(format!(
                "a host process is running here already ({})",
                dir.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::remove_file(dir.join(".stopping"));
    file.set_len(0)?;
    write!(file, "{}", std::process::id())?;
    Ok(file)
}

pub(crate) fn output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The machine's name (no `hostname` program: a PATH without one too).
pub(crate) fn hostname() -> String {
    crate::platform::hostname()
}

/// A file this host keeps, read as T (None: not there, or not one).
pub(crate) fn read_kept<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// (any JSON: a file or a line as another program or a head wrote it, read here)
pub(crate) fn read_json(path: &Path) -> Option<Value> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

/// value as compact JSON (links, pins, endpoints).
pub(crate) fn write_json(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    atomic::write_json(path, value, None, atomic::Options::default()).map(drop)
}

/// value as indented JSON (sessions, server.json, senders).
pub(crate) fn write_json_indented(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    let value = serde_json::to_value(value).map_err(io::Error::other)?;
    atomic::write_json(path, &value, Some(1), atomic::Options::default()).map(drop)
}

/// bytes written whole; a full disk keeps the file before (said once) and isn't an error.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic::write(path, bytes, atomic::Options::default()).map(drop)
}

/// bytes written whole, any failure an error: what a caller must say didn't happen.
pub(crate) fn write_strict(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    atomic::write(path, bytes, atomic::Options { mode, strict: true }).map(drop)
}

pub(crate) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub(crate) fn timestamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

/// (any JSON: a file or a line as another program or a head wrote it, read here)
pub(crate) fn id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| is_id(s))
}

pub(crate) use baude_wire::text::is_id;

pub(crate) fn new_id() -> String {
    Uuid::new_v4().to_string()
}

/// (any JSON: a file or a line as another program or a head wrote it, read here)
pub(crate) fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

pub(crate) fn shorten(text: &str, length: usize) -> String {
    text.chars().take(length).collect()
}

pub(crate) fn tidy(text: &str, length: usize) -> String {
    shorten(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        length,
    )
}

pub(crate) fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        // (~//x is ~/x: joined as it is, /x would take the place of home)
        Some(path) => home().join(path.trim_start_matches('/')),
        None if path == "~" => home(),
        None => PathBuf::from(path),
    }
}

/// Are a and b the same folder (each as `real` spells it: a missing one too)?
pub fn same_dir(a: &Path, b: &Path) -> bool {
    real(a) == real(b)
}

pub(crate) fn real(path: &Path) -> PathBuf {
    let base = env::current_dir().unwrap_or_default();
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    };
    // canonicalize each prefix so a missing suffix still has the same absolute
    // spelling as an existing path, including the /tmp symlink on macOS.
    let mut result = PathBuf::new();
    for component in absolute.components() {
        if component == std::path::Component::ParentDir {
            result.pop();
        } else {
            result.push(component);
            if let Ok(resolved) = result.canonicalize() {
                result = resolved;
            }
        }
    }
    result
}

#[derive(Default)]
pub(crate) struct Session {
    pub meta: crate::meta::Shared,
    pub viewers: BTreeMap<u64, bool>,
    pub allowed: BTreeSet<String>,
    pub environment: BTreeMap<String, String>,
    pub process: Option<super::agent::Agent>,
    /// How its agent running was contained as it was launched.
    pub contained: Option<crate::policy::Sandbox>,
    /// The running adapter was launched with an older MCP server set.
    pub tools_changed: bool,
    pub busy: bool,
    /// When its turn going on began.
    pub turn_began: Option<f64>,
    /// When the turn going on was interrupted, till it ends: one not ended INTERRUPT_GRACE after is stopped
    /// (sessions::interrupts_overdue).
    pub interrupted: Option<Instant>,
    pub asks: BTreeMap<String, crate::agentmsg::Held>,
    pub ask_due: BTreeMap<String, Instant>,
    pub answerers: BTreeSet<u64>,
    pub answerer_left: Option<Instant>,
    /// Live permission changes in submission order, independent of whether the
    /// requesting window remains connected to receive the answer.
    pub pending_modes: Vec<crate::sessions::PendingMode>,
    pub routes: BTreeMap<String, (u64, Option<RpcId>)>,
    pub init: Vec<(u64, Option<RpcId>)>,
    pub attached: bool,
    pub deleting: Option<(u64, Value)>,
    pub track: crate::track::Track,
    pub queue_held: bool,
    /// Reconsider these messages on the idle watch when their writers regain access.
    pub queue_access_held: BTreeSet<String>,
    /// Its queue kept past a turn a revert stopped: sent at the next turn's end or a send-now.
    pub queue_left: bool,
    /// Its agent sent a follow-up at the turn going on (not one the host keeps): one more turn of its own to come.
    pub sent_at_turn: bool,
    /// When a turn ended with such a follow-up sent at it: that's its agent's still, for a moment (sessions::owes_turn).
    pub followed_at: Option<f64>,
    /// A turn ended as its agent was being stopped, with messages queued: sent once that's gone.
    pub queue_due: bool,
    /// What its agent was refused for, its sign-in, is made good: another agent started with its next message, whatever
    /// this one still runs.
    pub login_changed: bool,
    /// A remote Bot's Home.md, fetched for its child before its agent starts (prefetch_bot_memory).
    pub remote_bot_memory: Option<String>,
    /// At its browser's tools now (Emission's: what its browser glows for), and whose call's begun (None: its own,
    /// else a subagent's Agent call id).
    pub acting: bool,
    pub acting_by: BTreeMap<Option<String>, bool>,
    /// Its agent streams what it writes (text come whole after is what was streamed already).
    pub streamed: bool,
    /// Its transcript being scanned off the host's lock for what an agent's message changed (sessions::scan_soon),
    /// and another scan wanted once that one's done.
    pub scanning: bool,
    pub scan_again: bool,
    /// Its turn's latest tool calls in plain words (the newest last): Inbox Running's lines (#492).
    pub doing: Vec<Doing>,
    /// What its turn's tools looked at: browser, terminal, Running's pictures (#492).
    pub peeks: BTreeMap<String, Peek>,
    pub scan: TranscriptInfo,
    /// The request id of the host's own get_context_usage still unanswered.
    pub context_route: Option<String>,
    /// More top-level messages arrived while the host awaited a context count.
    pub context_pending: bool,
    /// Renames its claude was asked to make: route id -> (connection, request, title, when it's done without it).
    pub renames: BTreeMap<String, (u64, crate::server::Req, String, Instant)>,
}

/// A tool call of a turn's, in plain words, and when it began.
#[derive(Clone, Debug)]
pub(crate) struct Doing {
    pub text: String,
    pub at: f64,
}

/// What a turn's tool looked at (its browser, a terminal: its id), and when.
#[derive(Clone, Debug)]
pub(crate) struct Peek {
    pub at: f64,
    pub id: Option<String>,
}

impl Session {
    /// What its turn's tools looked at, of this turn (peek's).
    pub fn this_turns_peeks(&self) -> BTreeMap<String, Peek> {
        self.peeks
            .iter()
            .filter(|(_, v)| v.at >= self.turn_began.unwrap_or(0.0))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    pub fn session_id(&self) -> &str {
        &self.meta.id
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        if self.meta.ephemeral || self.meta.draft || self.meta.listed_only {
            return Ok(());
        }
        write_json_indented(&session_file(dir, self.session_id()), &self.meta)
    }

    /// Whether its agent has been given anything: not a new chat, nor one whose first message still waits in its queue.
    pub(crate) fn begun(&self, dir: &Path) -> bool {
        !self.meta.draft && (self.busy || self.transcript(dir).is_some())
    }

    pub fn transcript(&self, dir: &Path) -> Option<PathBuf> {
        self.transcript_finder(dir).find()
    }

    /// Where to look for its transcript, taken under the lock and looked for (find) off it.
    pub(crate) fn transcript_finder(&self, dir: &Path) -> TranscriptFinder {
        TranscriptFinder::of(&self.meta, dir)
    }

    /// Its title as the listing gives it: its own, its transcript's, else its prompt's words.
    pub(crate) fn title(&self) -> Option<String> {
        let prompt = || Some(titled(self.meta.prompt.as_deref()?)).filter(|words| !words.is_empty());
        self.meta
            .title
            .clone()
            .filter(|t| !t.is_empty())
            .or_else(|| self.scan.title())
            .or_else(prompt)
    }

    /// What it's called wherever it's named: a Bot's name alone ("Bot" if it has none), else its title.
    pub(crate) fn name(&self) -> Option<String> {
        match &self.meta.bot {
            Some(bot) if !bot.name.is_empty() => Some(bot.name.clone()),
            Some(_) => Some("Bot".into()),
            None => self.title(),
        }
    }

    pub fn keeps_transcript(&self) -> bool {
        self.meta.model.as_deref().is_some_and(|model| model.contains('/'))
    }

    /// What a scan of its transcript off the host's lock starts from (scanned): where to look, and what's read of it.
    pub(crate) fn to_scan(&self, dir: &Path) -> ToScan {
        ToScan {
            finder: self.transcript_finder(dir),
            keeps_transcript: self.keeps_transcript(),
            picture_path: self
                .meta
                .bot
                .is_some()
                .then(|| bot_dir(dir, &self.meta).join("picture")),
            info: self.scan.clone(),
        }
    }

    /// A scan done off the lock kept: its transcript's path (an agent's, as found) and what's read of it.
    pub(crate) fn scanned(&mut self, dir: &Path, scanned: Scanned) -> io::Result<()> {
        if !self.keeps_transcript()
            && let Some(path) = scanned.path.as_ref()
            && self.meta.path.as_deref() != path.to_str()
        {
            self.meta.path = Some(path.to_string_lossy().into_owned());
            self.save(dir)?;
        }
        self.scan = scanned.info;
        Ok(())
    }

    pub fn rescan(&mut self, dir: &Path) -> io::Result<()> {
        let path = self.transcript(dir);
        if !self.keeps_transcript()
            && let Some(path) = path.as_ref()
            && self.meta.path.as_deref() != path.to_str()
        {
            self.meta.path = Some(path.to_string_lossy().into_owned());
            self.save(dir)?;
        }
        let stat = path.as_ref().and_then(|path| fs::metadata(path).ok());
        self.scan.read(path.as_deref(), stat.as_ref());
        self.scan.transcript_path = path.as_ref().map(|p| p.to_string_lossy().into_owned());
        self.scan.subagents_mtime = if self.keeps_transcript() {
            0
        } else {
            subagents(path.as_deref())
                .values()
                .map(mtime_ns)
                .max()
                .unwrap_or(0)
        };
        if self.meta.bot.is_some() {
            self.scan.picture_mtime = fs::metadata(bot_dir(dir, &self.meta).join("picture"))
                .ok()
                .map(|st| mtime(&st));
        }
        Ok(())
    }

    /// Bash and PowerShell calls running, oldest first; a call waiting on its own permission ask hasn't started.
    pub fn running_commands(&self) -> Vec<wire::Command> {
        let asked: Vec<&str> =
            self.asks.values().filter_map(|ask| ask.asked.tool_use_id.as_deref()).collect();
        self.track.commands(&asked)
    }

    /// The per-session state needed to build a wire::Session, captured under the host lock so the listing assembly and
    /// cross-module reads (accounts, tasks, resumed chats, phones) can happen off the lock.
    pub(crate) fn listing_snapshot(
        &self,
        bot_of: Option<wire::BotOf>,
        browser: wire::BotRef,
        delivery_hold: Option<String>,
        contained: (wire::AgentPolicy, wire::SandboxState),
    ) -> ListingSnapshot {
        let working = self.busy && self.asks.is_empty();
        let state = if self.process.is_none() {
            wire::SessionState::Stopped
        } else if !self.asks.is_empty() {
            wire::SessionState::Waiting
        } else if self.busy {
            wire::SessionState::Working
        } else {
            wire::SessionState::Idle
        };
        let peeks = if working {
            self.this_turns_peeks()
                .into_keys()
                .filter_map(|k| match k.as_str() {
                    "browser" => Some(wire::SessionPeeksItem::Browser),
                    "terminal" => Some(wire::SessionPeeksItem::Terminal),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        let doing = if working {
            let began = self.turn_began.unwrap_or(0.0);
            self.doing
                .iter()
                .filter(|d| d.at >= began)
                .map(|d| wire::SessionDoingItem { text: d.text.clone(), at: number(d.at) })
                .collect()
        } else {
            Vec::new()
        };
        let asks = self
            .asks
            .iter()
            .map(|(rid, ask)| wire::Ask {
                request_id: rid.clone(),
                tool: Some(ask.asked.tool_name.clone()),
                input: Some(match shown(&ask.input(), 0) {
                    Value::Object(map) => Some(map.into_iter().collect()),
                    _ => None,
                }),
            })
            .collect();
        ListingSnapshot {
            meta: self.meta.clone(),
            elsewhere: self.meta.desktop && !self.busy && self.asks.is_empty()
                && self.scan.signature.is_some_and(|(_, _, size, time)| {
                    crate::desktopchats::active(size, time as f64 / 1e9, self.meta.written, now())
                }),
            scan: self.scan.clone(),
            title: self.title(),
            state,
            commands: self.running_commands(),
            running_tasks: self.track.running_tasks(),
            running_subagents: self.track.running_subagents(),
            peeks,
            doing,
            acting: self.acting && working,
            always_allow: self.allowed.iter().cloned().collect(),
            asks,
            bot_of,
            browser,
            delivery_hold,
            contained,
        }
    }
}

/// Snapshot of a session's in-memory fields for building a wire::Session off the host lock.
pub(crate) struct ListingSnapshot {
    delivery_hold: Option<String>,
    /// Its agent's policy, and how it's really contained.
    contained: (wire::AgentPolicy, wire::SandboxState),
    elsewhere: bool,
    meta: crate::meta::Shared,
    scan: TranscriptInfo,
    title: Option<String>,
    state: wire::SessionState,
    commands: Vec<wire::Command>,
    running_tasks: Vec<String>,
    running_subagents: Vec<wire::Subagent>,
    peeks: Vec<wire::SessionPeeksItem>,
    doing: Vec<wire::SessionDoingItem>,
    acting: bool,
    always_allow: Vec<String>,
    asks: Vec<wire::Ask>,
    bot_of: Option<wire::BotOf>,
    browser: wire::BotRef,
}

impl ListingSnapshot {
    /// Assemble the wire::Session off the host lock with zero disk I/O (transcript path, subagent mtime, and bot
    /// picture mtime are populated during the off-lock transcript scan / rescan).
    pub(crate) fn into_session(self, dir: &Path) -> wire::Session {
        let meta = &self.meta;
        let info = &self.scan;
        let bot_name = meta.bot_name();
        let context = meta.context_usage.clone().filter(|c| {
            c.max_tokens
                .clone()
                .flatten()
                .and_then(|m| m.as_i64())
                .unwrap_or(0)
                > 0
                || c.show_without_limit == Some(true)
        });
        let context = context.map(|c| wire::ContextUsage { categories: None, ..c });
        let (account, account_gone, account_disabled) = crate::accounts::listed(meta);
        let (task_asks, task_runs) = crate::tasks::listed(&meta.id, meta.bot.is_some());
        let (exhausted, resets) = crate::hostresume::listed(dir, meta);
        let born = info.born.map_or(meta.created, |born| born.min(meta.created));
        wire::Session {
            id: meta.id.clone(),
            title: Some(self.title),
            cwd: Some(Some(meta.cwd.clone())),
            model: Some(meta.model.clone()),
            fast: Some(meta.fast),
            effort: Some(meta.effort.clone()),
            mode: Some(meta.mode.clone()),
            next_permission_mode: meta.next_permission_mode.clone(),
            delivery_hold: self.delivery_hold,
            group: Some(meta.group.clone()),
            created: Some(Some(number(born))),
            said: Some(Some(number(match info.said.or(meta.said) {
                Some(said) => said.max(meta.said.unwrap_or(0.0)),
                None => meta.created,
            }))),
            updated: Some(Some(number(info.stat().map_or(meta.created, |(_, time)| time as f64 / 1e9)))),
            size: Some(info.stat().map_or(0, |(size, _)| size as i64).into()),
            state: Some(self.state),
            prompts: Some((info.prompts as i64).into()),
            cli_id: Some(meta.cli_id.clone()),
            transcript: Some(info.transcript_path.clone()),
            archived: Some(meta.archived),
            draft: Some(meta.draft),
            written: Some(meta.written.map(|w| (w as i64).into())),
            subagents: Some(number(info.subagents_mtime as f64)),
            commands: Some(self.commands),
            running_tasks: Some(self.running_tasks),
            running_subagents: Some(self.running_subagents),
            cut: Some(meta.cut.map(number)),
            bot: Some(bot_name.map(|name| wire::BotListing {
                name: name.to_owned(),
                since: Some(meta.bot.as_ref().and_then(|b| b.since).map(number)),
                picture: Some(info.picture_mtime.map(number)),
            })),
            rotated: Some(bot_name.and(meta.rotated).map(number)),
            autofix: Some(meta.autofix.as_ref().map(crate::autofix::listing)),
            peeks: Some(self.peeks),
            doing: Some(self.doing),
            acting: Some(self.acting),
            context: Some(context),
            on_phone: Some(crate::phones::on_phone(&meta.id)),
            fork_from: Some(meta.fork_from.clone()),
            browser: Some(Some(self.browser)),
            bot_of: Some(self.bot_of),
            spawned_by: Some(meta.spawned_by.clone()),
            bot_child_archive_at: Some(meta.bot_child_archive_at.map(number)),
            task_runs: Some(task_runs),
            task_asks: Some(task_asks),
            task_run: Some(meta.task_run.as_ref().map(|t| t.run.clone())),
            desktop: Some(meta.desktop),
            taken_up: None,
            elsewhere: Some(self.elsewhere),
            copies: Some(crate::plain_chats::copies(meta.agent_id()).len() as i64).filter(|n| *n > 0).map(Into::into),
            start_key: Some(meta.start_key.clone()),
            account: Some(account.as_ref().and_then(baude_accounts::Account::shown)),
            account_gone: Some(account_gone),
            account_disabled: Some(account_disabled),
            account_exhausted: Some(exhausted),
            account_resets: Some(resets.map(number)),
            resume_at: Some(meta.resume_at.map(number)),
            held: Some(meta.held.clone()),
            senders: Some((meta.senders as i64).into()),
            always_allow: Some(self.always_allow),
            asks: Some(self.asks),
            ended: Some(meta.ended.clone()),
            seen: Some(meta.seen.clone()),
            operator: Some(meta.operator.clone()),
            shares: Some(crate::access::ChatAccess::wire_shares(meta)),
            // (this machine's own user's; anybody else's, as they're told it: outbox::View)
            can: Some(wire::SessionCan::Write),
            profile: Some(meta.profile.clone()),
            policy: Some(self.contained.0),
            sandbox: Some(self.contained.1),
        }
    }
}

/// A wire message as it's sent.
/// (any JSON: a file or a line as another program or a head wrote it, read here)
pub(crate) fn encode(message: impl baude_wire::Message) -> Value {
    serde_json::to_value(message).expect("a wire type encodes")
}

/// A wire enum's name, as the wire has it (its serde name).
pub(crate) fn tag<T: serde::Serialize>(t: &T) -> String {
    match serde_json::to_value(t) {
        Ok(Value::String(s)) => s,
        _ => String::new(),
    }
}

/// A number as the wire has it (a NaN or infinity, which JSON hasn't, as 0).
pub(crate) fn number(x: f64) -> serde_json::Number {
    serde_json::Number::from_f64(x).unwrap_or_else(|| 0.into())
}

/// A wire type made from what a module not yet on the wire's types builds as JSON (its Default if it isn't one).
pub(crate) fn from_json<T: serde::de::DeserializeOwned + Default>(value: impl serde::Serialize) -> T {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .unwrap_or_default()
}

/// An ask's input as a listing shows it: long strings cut short, deep or long things summed up.
fn shown(value: &Value, depth: usize) -> Value {
    use baude_wire::ASK_PREVIEW_CHARS;
    match value {
        Value::String(s) if s.chars().count() > ASK_PREVIEW_CHARS => {
            json!(s.chars().take(ASK_PREVIEW_CHARS).chain(['…']).collect::<String>())
        }
        Value::Object(o) if depth < 3 => Value::Object(
            o.iter()
                .take(20)
                .map(|(k, v)| (k.clone(), shown(v, depth + 1)))
                .collect(),
        ),
        Value::Array(a) if depth < 3 => {
            Value::Array(a.iter().take(20).map(|v| shown(v, depth + 1)).collect())
        }
        Value::Object(_) => json!("(dict)"),
        Value::Array(_) => json!("(list)"),
        other => other.clone(),
    }
}

/// How much of its window an agent says it's used (Claude Code's get_context_usage answer, or an adapter's own).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ContextSaid {
    #[serde(deserialize_with = "given::lenient")]
    total_tokens: Option<Integer>,
    #[serde(deserialize_with = "given::lenient")]
    max_tokens: Option<Integer>,
    #[serde(deserialize_with = "given::truthy")]
    show_without_limit: bool,
    #[serde(deserialize_with = "given::each")]
    categories: Vec<given::Object<CategorySaid>>,
}

#[derive(Clone, Debug, Deserialize)]
struct CategorySaid {
    name: String,
    tokens: Option<serde_json::Number>,
    #[serde(default, deserialize_with = "given::string")]
    kind: Option<String>,
}

impl ContextSaid {
    /// As it's kept: None for one with neither a window nor a wish to be shown without one.
    pub(crate) fn kept(self) -> Option<ContextUsage> {
        let max_tokens = self.max_tokens.filter(|t| t.as_number().as_f64().is_some_and(|t| t > 0.0));
        if max_tokens.is_none() && !self.show_without_limit {
            return None;
        }
        let category = |given::Object(c): given::Object<CategorySaid>| wire::ContextCategory {
            name: c.name,
            tokens: (c.tokens.and_then(|t| t.as_f64()).unwrap_or_default() as i64).into(),
            kind: Some(c.kind),
        };
        Some(ContextUsage {
            total_tokens: Some(self.total_tokens),
            max_tokens: Some(max_tokens),
            show_without_limit: Some(self.show_without_limit),
            categories: Some(self.categories.into_iter().map(category).collect()),
        })
    }
}

/// Whether a value is truthy, for fields a head may send as any JSON.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

pub(crate) fn load_sessions(dir: &Path) -> BTreeMap<String, Session> {
    let mut entries: Vec<_> = fs::read_dir(dir.join("sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    entries
        .into_iter()
        .filter_map(|entry| {
            let text = fs::read(entry.path()).ok()?;
            let meta: crate::meta::SessionMeta = serde_json::from_slice(&text)
                .map_err(|e| eprintln!("baude-server: {}: {e}", entry.path().display()))
                .ok()?;
            let sid = meta.id.clone();
            let mut scan = TranscriptInfo::default();
            if meta.bot.is_some() {
                scan.picture_mtime = fs::metadata(bot_dir(dir, &meta).join("picture"))
                    .ok()
                    .map(|st| mtime(&st));
            }
            let mut session = Session { meta: meta.into(), scan, ..Session::default() };
            // (where it was when last read: looked for anywhere else by its scan)
            session.scan.unread = match session.transcript_finder(dir) {
                TranscriptFinder::Kept(path) => Some(path),
                TranscriptFinder::Agent { path, .. } => path,
            }
            .and_then(|path| fs::metadata(path).ok())
            .map(|st| (st.len(), mtime_ns(&st)));
            // Only the old on-disk format lacks attribution. Stamp it once
            // before startup can resume a turn, leaving newer writers intact.
            let mut migrated = false;
            let meta = &mut *session.meta;
            if meta.queue_writers.is_empty() && let Some(queue) = &meta.queue {
                for turn in &queue.turns {
                    meta.queue_writers.insert(turn.id.clone(), crate::agent_access::Writer::Host);
                    migrated = true;
                }
            }
            for writer in meta.waits_on.iter_mut().map(|w| &mut w.writer)
                .chain(meta.reports.iter_mut().map(|r| &mut r.writer))
            {
                if writer.is_none() {
                    *writer = Some(crate::agent_access::Writer::Host);
                    migrated = true;
                }
            }
            if let Some(af) = &mut meta.autofix && af.writer.is_none() {
                af.writer = Some(crate::agent_access::Writer::Host);
                migrated = true;
            }
            if migrated && let Err(e) = session.save(dir) {
                eprintln!("baude-server: saving delivery writers for {sid}: {e}");
            }
            Some((sid, session))
        })
        .collect()
}

pub(crate) fn session_file(dir: &Path, sid: &str) -> PathBuf {
    dir.join("sessions").join(format!("{sid}.json"))
}

pub(crate) fn bot_dir(dir: &Path, meta: &crate::meta::SessionMeta) -> PathBuf {
    if meta.shared {
        // (the host's Shared notebook, laid out as a Bot's docs are: shared.rs)
        return dir.join("shared");
    }
    if let Some(folder) = meta.bot_folder.as_deref().filter(|f| {
        let mut parts = Path::new(f).components();
        matches!(parts.next(), Some(std::path::Component::Normal(_))) && parts.next().is_none()
    }) {
        return dir.join("bots").join(folder);
    }
    dir.join("bots")
        .join(&meta.id)
}

/// A session's transcript to look for (Session.transcript_finder).
pub(crate) enum TranscriptFinder {
    Kept(PathBuf),
    Agent {
        path: Option<PathBuf>,
        cli_id: String,
    },
}

impl TranscriptFinder {
    pub(crate) fn of(chat: &crate::meta::SessionMeta, dir: &Path) -> Self {
        // (one that runs on another program than Claude's: kept by the host itself)
        if chat.model.as_deref().is_some_and(|model| model.contains('/')) {
            return Self::Kept(dir.join("transcripts").join(format!("{}.jsonl", chat.id)));
        }
        Self::Agent { path: chat.path.as_ref().map(PathBuf::from), cli_id: chat.agent_id().to_owned() }
    }

    pub(crate) fn find(self) -> Option<PathBuf> {
        match self {
            TranscriptFinder::Kept(path) => path.is_file().then_some(path),
            TranscriptFinder::Agent { path, cli_id } => path
                .filter(|p| p.is_file())
                .or_else(|| find_transcript(&cli_id)),
        }
    }
}

pub(crate) fn find_transcript(sid: &str) -> Option<PathBuf> {
    let config = env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".claude"));
    let file = format!("{sid}.jsonl");
    fs::read_dir(config.join("projects"))
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(&file))
        .find(|path| path.is_file())
}

pub(crate) fn mtime(st: &fs::Metadata) -> f64 {
    crate::platform::mtime(st)
}

fn mtime_ns(st: &fs::Metadata) -> i128 {
    crate::platform::mtime_ns(st)
}

/// A chat's transcript to scan off the host's lock (Session::to_scan).
pub(crate) struct ToScan {
    finder: TranscriptFinder,
    keeps_transcript: bool,
    picture_path: Option<PathBuf>,
    info: TranscriptInfo,
}

/// What a scan off the lock found (Session::scanned).
pub(crate) struct Scanned {
    pub(crate) path: Option<PathBuf>,
    info: TranscriptInfo,
}

impl ToScan {
    /// Its transcript found, and what's new in it read: file I/O, done off the host's lock.
    pub(crate) fn scan(self) -> Scanned {
        let path = self.finder.find();
        let stat = path.as_ref().and_then(|p| fs::metadata(p).ok());
        let mut info = self.info;
        info.read(path.as_deref(), stat.as_ref());
        info.transcript_path = path.as_ref().map(|p| p.to_string_lossy().into_owned());
        info.subagents_mtime = if self.keeps_transcript {
            0
        } else {
            subagents(path.as_deref())
                .values()
                .map(mtime_ns)
                .max()
                .unwrap_or(0)
        };
        info.picture_mtime = self
            .picture_path
            .as_deref()
            .and_then(|p| fs::metadata(p).ok())
            .map(|st| mtime(&st));
        Scanned { path, info }
    }
}

#[derive(Clone, Default)]
pub(crate) struct TranscriptInfo {
    signature: Option<(u64, u64, u64, i128)>,
    /// Its size and mtime as its host started, listed till it's first been read. (Listed as empty till then, a chat
    /// opened meanwhile was read whole, and an app's own copy of it let go of as another's.)
    unread: Option<(u64, i128)>,
    offset: u64,
    /// What its records name it: a custom title (a rename), an agent name, a terminal claude's summary.
    title: Option<String>,
    agent_name: Option<String>,
    summary: Option<String>,
    first_prompt: Option<String>,
    last_prompt: Option<String>,
    /// prompt_words, kept as its transcript's read: a title's asked for far more often than it changes.
    words: Option<String>,
    prompts: usize,
    born: Option<f64>,
    said: Option<f64>,
    pub(crate) transcript_path: Option<String>,
    pub(crate) subagents_mtime: i128,
    pub(crate) picture_mtime: Option<f64>,
}

impl TranscriptInfo {
    /// Its transcript's size and mtime, as last read, or as it was found.
    fn stat(&self) -> Option<(u64, i128)> {
        self.signature.map(|(_, _, size, time)| (size, time)).or(self.unread)
    }

    /// Its title: a rename, else an agent name, else a summary, else
    /// its first (or last) prompt's words.
    pub(crate) fn title(&self) -> Option<String> {
        if let Some(t) = self
            .title
            .as_ref()
            .or(self.agent_name.as_ref())
            .or(self.summary.as_ref())
        {
            return Some(t.clone());
        }
        self.words.clone()
    }

    /// Its first (or last) prompt as its title.
    fn prompt_words(&self) -> Option<String> {
        let typed = self.first_prompt.as_deref().or(self.last_prompt.as_deref())?;
        Some(titled(typed)).filter(|words| !words.is_empty())
    }

    fn read(&mut self, path: Option<&Path>, stat: Option<&fs::Metadata>) {
        let Some((path, stat)) = path.zip(stat) else {
            *self = Self::default();
            return;
        };
        let (dev, ino) = crate::platform::file_dev_ino(stat);
        let signature = (dev, ino, stat.len(), mtime_ns(stat));
        if self.signature == Some(signature) {
            return;
        }
        let again = self
            .signature
            .is_some_and(|(sdev, inode, len, _)| (sdev, inode) != (dev, ino) || len >= stat.len());
        let Ok(mut lines) = FileLines::open(path, if again { 0 } else { self.offset }) else { return };
        if again {
            *self = Self::default();
        }
        let untyped = self.first_prompt.is_none();
        while let Some(line) = lines.next_whole() {
            let Some(line) = Line::of(line).filter(|l| !l.sidechain) else {
                continue;
            };
            match line.kind.as_deref().unwrap_or_default() {
                "custom-title" => self.title = line.custom_title.clone().or(self.title.take()),
                "agent-name" => self.agent_name = line.agent_name.clone().or(self.agent_name.take()),
                "last-prompt" => self.last_prompt = line.last_prompt.clone().or(self.last_prompt.take()),
                "summary" => self.summary = line.summary.clone().or(self.summary.take()),
                _ => {}
            }
            if let Some(when) = line.at() {
                let when = when.as_second() as f64 + f64::from(when.subsec_nanosecond()) / 1e9;
                self.born.get_or_insert(when);
                self.said = Some(self.said.unwrap_or(when).max(when));
            }
            if is_prompt(&line) {
                self.prompts += 1;
                if self.first_prompt.is_none() {
                    self.first_prompt =
                        Some(command_text(&prompt_texts(&line.message.content).into_iter().next().unwrap_or_default()));
                }
            }
        }
        // (the first prompt never changes once it's there; till then it's the last-prompt record's)
        if untyped {
            self.words = self.prompt_words();
        }
        self.offset = lines.done;
        self.signature = Some(signature);
    }
}

const STOPPED: &str = "[Request interrupted by user";
const NOT_TYPED: &[&str] = &[
    "<system-reminder",
    "<local-command",
    "Caveat:",
    "<task-notification",
    "<ci-monitor-event",
    STOPPED,
];

/// The parts of a user message the person wrote: text blocks, leading reminders taken off,
/// injected text left out.
fn prompt_texts(content: &Content) -> Vec<String> {
    content
        .texts()
        .into_iter()
        .map(baude_wire::text::strip_reminders)
        .filter(|t| {
            !t.trim().is_empty()
                && !baude_wire::is_image_scale_note(t)
                && !NOT_TYPED.iter().any(|n| t.trim_start().starts_with(n))
        })
        .map(str::to_owned)
        .collect()
}

/// A user record the person typed.
pub(crate) fn is_prompt(line: &Line) -> bool {
    let content = &line.message.content;
    let has = |kind: &str| content.blocks().iter().any(|b| b.is(kind));
    line.users() && !has("tool_result") && (!prompt_texts(content).is_empty() || has("image"))
}

/// '<command-name>/foo</command-name><command-args>x</command-args>' -> '/foo x'.
fn command_text(text: &str) -> String {
    let tag = |name: &str| {
        let open = format!("<{name}>");
        let start = text.find(&open)? + open.len();
        let end = text[start..].find(&format!("</{name}>"))?;
        Some(text[start..start + end].trim().to_owned())
    };
    match tag("command-name") {
        Some(name) => format!("{name} {}", tag("command-args").unwrap_or_default())
            .trim()
            .to_owned(),
        None => text.to_owned(),
    }
}

/// What was typed as a chat's title: its words, a paste's wrappers taken off.
fn titled(typed: &str) -> String {
    baude_plaintext::title(&clean_prompt(typed))
}

/// Paste wrappers taken off.
fn clean_prompt(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    loop {
        let at = [rest.find("<pasted_content"), rest.find("</pasted_content")]
            .into_iter()
            .flatten()
            .min();
        let Some(i) = at else { break };
        let Some(j) = rest[i..].find('>') else { break };
        out.push_str(&rest[..i]);
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out.trim().to_owned()
}

#[cfg(test)]
#[test]
fn a_page_from_part_way_through_a_line_says_where_the_line_starts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.jsonl");
    // (a short line, a picture's far longer than a look back, a short one)
    let picture = 700_000;
    fs::write(&path, format!("one\n{}\nlast\n", "p".repeat(picture))).unwrap();
    let line = |offset: i64| read_lines(Some(&path), Some(offset), Some(1000), false).line.and_then(|n| n.as_i64());
    let last = 4 + picture as i64 + 1;
    assert_eq!([0, 2, 4, 5, last - 1, last, last + 2].map(line), [None, Some(0), None, Some(4), Some(4), None, Some(last)]);
    let page = read_lines(Some(&path), Some(last - 10), Some(1000), false);
    assert_eq!((page.offset, page.next), (Some((last - 10).into()), page.size));
    // (a piece of the picture, no more than it's asked)
    let piece = read_lines(Some(&path), Some(100), Some(50), true);
    assert_eq!((piece.next, piece.data), (Some(150.into()), Some(STANDARD.encode("p".repeat(50)))));
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn a_path_from_home_stays_in_it() {
        assert_eq!(expand("~"), home());
        assert_eq!(expand("~/x"), home().join("x"));
        assert_eq!(expand("~//x"), home().join("x"));
        assert_eq!(expand("/x"), PathBuf::from("/x"));
        assert_eq!(expand("~other/x"), PathBuf::from("~other/x"));
    }

    #[test]
    fn a_first_prompt_takes_the_last_prompt_records_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let mut info = TranscriptInfo::default();
        let mut text = String::new();
        for (line, title) in [
            (r#"{"type":"last-prompt","lastPrompt":"**Old** words"}"#, "Old words"),
            (r#"{"type":"last-prompt","lastPrompt":"Newer words"}"#, "Newer words"),
            (r#"{"type":"user","message":{"content":"Fix `__init__.py`"}}"#, "Fix __init__.py"),
            (r#"{"type":"user","message":{"content":"And then this"}}"#, "Fix __init__.py"),
        ] {
            text += line;
            text += "\n";
            fs::write(&path, &text).unwrap();
            info.read(Some(&path), Some(&fs::metadata(&path).unwrap()));
            assert_eq!(info.title().as_deref(), Some(title), "{line}");
        }
    }

    #[test]
    fn a_context_count_is_kept_as_its_agent_said_it() {
        let kept = |said: Value| given::read_as::<ContextSaid>(&said).unwrap().kept().map(|c| json!(c));
        assert_eq!(
            kept(json!({"totalTokens": 5, "maxTokens": 200000, "percentage": 1.5, "categories": [
                {"name": "a", "tokens": 7.9, "kind": "deferred", "color": "x"}, {"name": "b", "tokens": null, "kind": 1},
                {"name": "c", "tokens": "7"}, {"tokens": 1}, "d", ["e", 5, "k"]]})),
            Some(json!({"totalTokens": 5, "maxTokens": 200000, "showWithoutLimit": false, "categories": [
                {"name": "a", "tokens": 7, "kind": "deferred"}, {"name": "b", "tokens": 0, "kind": null}]}))
        );
        assert_eq!(
            kept(json!({"totalTokens": 5.5, "maxTokens": 0, "showWithoutLimit": true})),
            Some(json!({"totalTokens": null, "maxTokens": null, "showWithoutLimit": true, "categories": []}))
        );
        assert_eq!((kept(json!({"totalTokens": 5})), kept(json!({"maxTokens": "7"}))), (None, None));
    }

    #[test]
    fn a_transcripts_title_is_its_first_prompts_words() {
        let mut info = TranscriptInfo::default();
        info.first_prompt = Some(command_text(
            &prompt_texts(&Content::Text(
                "<system-reminder>x</system-reminder>\n## **list**   the <pasted_content id=1>files</pasted_content>".into(),
            ))[0],
        ));
        info.words = info.prompt_words();
        assert_eq!(info.title().as_deref(), Some("list the files"));
        info.first_prompt = Some("Why is __init__.py in <pasted_content id=1>`src/*.rs`</pasted_content>?".into());
        assert_eq!(info.prompt_words().as_deref(), Some("Why is __init__.py in src/*.rs?"));
        info.summary = Some("Summed".into());
        assert_eq!(info.title().as_deref(), Some("Summed"));
        assert_eq!(
            command_text("<command-name>/foo</command-name><command-args> x </command-args>"),
            "/foo x"
        );
    }
}

fn subagent_dir(path: &Path) -> PathBuf {
    path.with_extension("").join("subagents")
}

fn subagents(path: Option<&Path>) -> BTreeMap<String, fs::Metadata> {
    let Some(path) = path else {
        return BTreeMap::new();
    };
    fs::read_dir(subagent_dir(path))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') || !(name.ends_with(".jsonl") || name.ends_with(".meta.json"))
            {
                return None;
            }
            let stat = entry.metadata().ok()?;
            stat.is_file().then_some((name, stat))
        })
        .collect()
}

fn chunk_limit(limit: Option<i64>) -> u64 {
    limit
        .filter(|n| *n != 0)
        .unwrap_or(1 << 20)
        .clamp(4096, 16 << 20) as u64
}

/// Where the line at offset starts: offset itself, if it's a line's start.
fn line_start(file: &mut File, offset: u64) -> io::Result<u64> {
    let mut end = offset;
    let mut block = Vec::new();
    while end > 0 {
        // (a short look first: most lines are)
        let start = end.saturating_sub(if end == offset { 4 << 10 } else { 256 << 10 });
        file.seek(SeekFrom::Start(start))?;
        block.clear();
        file.take(end - start).read_to_end(&mut block)?;
        if let Some(at) = block.iter().rposition(|b| *b == b'\n') {
            return Ok(start + at as u64 + 1);
        }
        end = start;
    }
    Ok(0)
}

pub(crate) fn read_lines(path: Option<&Path>, offset: Option<i64>, limit: Option<i64>, exact: bool) -> wire::TranscriptReply {
    let read = || -> io::Result<wire::TranscriptReply> {
        let mut file = File::open(path.ok_or_else(|| io::Error::other("no transcript"))?)?;
        let size = file.metadata()?.len();
        let offset = match offset {
            // (that much of its end)
            Some(n) if n < 0 => size.saturating_sub(n.unsigned_abs()),
            given => given.map(|n| n as u64).filter(|at| *at <= size).unwrap_or(0),
        };
        let line = line_start(&mut file, offset)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut data = Vec::new();
        // (exact: a piece of a line, as short as it's asked)
        let chunk = if exact { limit.map_or(1 << 20, |n| n.clamp(1, 16 << 20) as u64) } else { chunk_limit(limit) };
        loop {
            let start = data.len();
            (&mut file).take(chunk).read_to_end(&mut data)?;
            if exact || data.len() == start || data[start..].contains(&b'\n') || data.len() >= (64 << 20) {
                break;
            }
        }
        if !exact {
            data.truncate(data.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1));
        }
        Ok(wire::TranscriptReply {
            offset: Some((offset as i64).into()),
            next: Some(((offset + data.len() as u64) as i64).into()),
            size: Some((size as i64).into()),
            line: (line < offset).then(|| (line as i64).into()),
            data: Some(STANDARD.encode(data)),
            ..Default::default()
        })
    };
    read().unwrap_or_else(|_| wire::TranscriptReply {
        offset: Some(0.into()),
        next: Some(0.into()),
        size: Some(0.into()),
        data: Some(String::new()),
        ..Default::default()
    })
}

/// The transcript of the subagent of the session whose own is at path, by its file's name.
pub(crate) fn subagent_file(path: &Path, name: &str) -> Option<PathBuf> {
    // (a name alone, so it can't lead out of the folder)
    (name.ends_with(".jsonl") && !name.starts_with('.') && Path::new(name).file_name() == Some(name.as_ref()) && !name.contains('\\'))
        .then(|| subagent_dir(path).join(name))
        .filter(|file| file.is_file())
}

/// What the lines of a subagent's transcript that start before before come to.
fn done_before(file: &Path, before: u64) -> io::Result<baude_agentdone::Done> {
    use std::io::BufRead;
    let mut done = baude_agentdone::Done::default();
    let (mut file, mut line, mut at) = (io::BufReader::with_capacity(256 << 10, File::open(file)?), Vec::new(), 0);
    while at < before {
        line.clear();
        match file.read_until(b'\n', &mut line)? {
            0 => break,
            n => at += n as u64,
        }
        done.line(&line);
    }
    Ok(done)
}

/// A subagents asked with before: what the file's lines before there come to, in place of any of them.
pub(crate) fn count_subagent(path: Option<&Path>, name: &str, before: u64) -> wire::SubagentsReply {
    let counted = path.and_then(|path| {
        let file = subagent_file(path, name)?;
        let stat = fs::metadata(&file).ok()?;
        let done = done_before(&file, before).ok()?;
        Some(wire::SubagentFile {
            name: Some(name.to_owned()),
            size: Some((stat.len() as i64).into()),
            mtime: Some(i64::try_from(mtime_ns(&stat)).ok().map(Into::into)),
            done: Some(wire::SubagentDone {
                tool_uses: Some((done.tool_uses as i64).into()),
                total_tokens: Some((done.total_tokens as i64).into()),
                first: done.first.map(Into::into),
                last: done.last.map(Into::into),
            }),
            ..Default::default()
        })
    });
    wire::SubagentsReply { files: Some(counted.into_iter().collect()), more: Some(false), ..Default::default() }
}

/// only: the one file asked for, by name (None: all of them). metas: only the meta.json files, those that have changed.
/// have: where the head's copy of each is, {name: [size, mtime]} (the schema's items are any JSON).
pub(crate) fn read_subagents(
    path: Option<&Path>,
    only: Option<&str>,
    metas: bool,
    have: &BTreeMap<String, Vec<Value>>,
    limit: Option<i64>,
) -> wire::SubagentsReply {
    let Some(path) = path else {
        return wire::SubagentsReply {
            files: Some(Vec::new()),
            more: Some(false),
            ..Default::default()
        };
    };
    let mut room = chunk_limit(limit) as i64;
    let mut files = Vec::new();
    let mut more = false;
    // (picked from the folder's own list, so a name can't lead out of it)
    let wanted = |name: &str| only.is_none_or(|o| o == name) && (!metas || name.ends_with(".meta.json"));
    for (name, stat) in subagents(Some(path)).into_iter().filter(|(name, _)| wanted(name)) {
        let file = subagent_dir(path).join(&name);
        let had = have.get(&name);
        let offset = had.and_then(|h| h.first()).and_then(Value::as_u64).unwrap_or_default();
        let size = stat.len();
        let mtime_val = mtime_ns(&stat);
        let mtime_json = json!(mtime_val);
        let lines = name.ends_with(".jsonl");
        let changed = offset != size || (!lines && had.and_then(|h| h.get(1)) != Some(&mtime_json));
        if changed && room <= 0 {
            more = true;
            break;
        }
        if metas && !changed {
            continue;
        }
        let mut part = wire::SubagentFile {
            name: Some(name.clone()),
            size: Some((size as i64).into()),
            mtime: Some(i64::try_from(mtime_val).ok().map(Into::into)),
            offset: Some((offset as i64).into()),
            next: Some((offset as i64).into()),
            data: Some(String::new()),
            done: None,
        };
        if changed && lines {
            let got = read_lines(
                Some(&file),
                Some(if offset < size { offset as i64 } else { 0 }),
                Some(room),
                false,
            );
            let got_offset = got.offset.as_ref().and_then(|v| v.as_i64()).unwrap_or(0);
            let got_next = got.next.as_ref().and_then(|v| v.as_i64()).unwrap_or(0);
            let got_size = got.size.as_ref().and_then(|v| v.as_i64()).unwrap_or(0) as u64;
            let got_data = got.data.unwrap_or_default();
            part.offset = Some(got_offset.into());
            part.next = Some(got_next.into());
            part.size = Some((size.max(got_size) as i64).into());
            room -= got_next - got_offset;
            more |= !got_data.is_empty() && (got_next as u64) < got_size;
            part.data = Some(got_data);
        } else if changed {
            let mut data = Vec::new();
            if File::open(file)
                .and_then(|file| file.take(16 << 20).read_to_end(&mut data))
                .is_err()
            {
                continue;
            }
            part.offset = Some(0.into());
            part.next = Some((data.len() as i64).into());
            room -= data.len() as i64;
            part.data = Some(STANDARD.encode(data));
        }
        files.push(part);
    }
    wire::SubagentsReply {
        files: Some(files),
        more: Some(more),
        ..Default::default()
    }
}

/// This program's binary to start again (an MCP relay, pi-claude): the one an update put in place, else this
/// process's own (on Linux, a replaced one reads "… (deleted)": the path it was at is the new one).
pub(crate) fn own_exe() -> PathBuf {
    if let Some(exe) = crate::selfupdate::restart_exe() {
        return exe;
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("baude-daemon"));
    match exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(was) => PathBuf::from(was),
        None => exe,
    }
}

/// A companion app started by itself, a session of its own that outlives this process, what it says added to log.
/// label: the app's name.
pub(crate) fn start_companion(name: &str, label: &str, args: &[&str], cwd: &Path, log: &Path) -> io::Result<std::process::Child> {
    use std::process::Stdio;
    if let Some(folder) = log.parent() {
        mkdir(folder)?;
    }
    let log = fs::OpenOptions::new().append(true).create(true).open(log)?;
    let exe = companion(name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{label} isn't installed here (it comes with Baude's desktop: rust/BUILDING.md)"),
        )
    })?;
    let mut command = std::process::Command::new(exe);
    command.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    // (Windows' pipes are named by the variable as it is: the app has it as this process does)
    #[cfg(not(windows))]
    if let Some(dir) = env::var_os("BAUDE_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        command.env("BAUDE_RUNTIME_DIR", real(Path::new(&dir)));
    }
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    #[cfg(not(unix))]
    crate::platform::detach_std(&mut command);
    command.spawn()
}

/// The folder the apps' sockets are in (baude_pipe's), as every program here spells it.
pub(crate) fn apps_runtime() -> PathBuf {
    real(&runtime_dir())
}

/// A companion named one of names in the desktop apps installed from the site (client-core app_update's folders).
fn installed_companion(names: &[String]) -> Option<PathBuf> {
    let apps = env::var_os("BAUDE_APPS_DIR").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| {
        env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| env::home_dir().unwrap_or_default().join(".local/share"))
            .join("baude/apps")
    });
    for app in ["gpui"] {
        let folder = apps.join(app);
        let Ok(text) = fs::read_to_string(folder.join("installed.json")) else { continue };
        // (the apps' installed.json: client-core app_update's Installed, its version code read)
        #[derive(serde::Deserialize)]
        struct Installed {
            version_code: u64,
        }
        let Some(code) = serde_json::from_str::<Installed>(&text).ok().map(|i| i.version_code) else { continue };
        let version = folder.join(code.to_string());
        let mut dirs = vec![version.clone()];
        for entry in fs::read_dir(&version).into_iter().flatten().flatten() {
            let p = entry.path();
            dirs.push(p.join("Contents/MacOS"));
            dirs.push(p.join("bin"));
            dirs.push(p.clone());
        }
        if let Some(found) = dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file()) {
            return Some(found);
        }
    }
    None
}

/// A companion app's Rust binary (emission, multiplex, record, or Baude itself): BAUDE_<NAME>_BIN, else the one beside this program
/// (a release's, or a build's target folder), else one in the apps installed from the site, else the one on PATH. None: none here.
pub(crate) fn companion(name: &str) -> Option<PathBuf> {
    let var = format!("BAUDE_{}_BIN", name.to_uppercase());
    if let Some(p) = std::env::var_os(&var)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(p);
    }
    // (its build's name: emission-gpui; a plain name an older build's; .exe on Windows)
    let x = std::env::consts::EXE_SUFFIX;
    let names = if name == "baude" {
        [format!("frontend-gpui{x}"), format!("baude{x}")]
    } else {
        [format!("{name}-gpui{x}"), format!("{name}{x}")]
    };
    if let Some(dir) = own_exe().parent()
        && let Some(p) = names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
    {
        return Some(p);
    }
    // (the desktop apps installed from the site carry them: <data>/baude/apps/<app>/<version>/…, their .app's
    // Contents/MacOS on a Mac, the package's folder elsewhere; the newest of each)
    if let Some(p) = installed_companion(&names) {
        return Some(p);
    }
    let on_path = names.iter().find_map(|n| which::which(n).ok())?;
    let text = std::fs::read(&on_path).ok()?;
    let script = String::from_utf8_lossy(&text[..text.len().min(4096)]).into_owned();
    // (a command Baude wrote (# baude:) whose program's gone, a version an update let go of: not one to start)
    (!script.starts_with("#!/bin/sh\n# baude:") || wrapper_runs(&script)).then_some(on_path)
}

/// Whether a command Baude wrote in ~/.local/bin runs a program that's there: its exec's program (as app_list's
/// shell_quote wrote it: '…' with '\'' for a ', or a bare word).
fn wrapper_runs(script: &str) -> bool {
    let Some(line) = script.lines().find_map(|l| l.strip_prefix("exec ")) else { return false };
    let program = match line.strip_prefix('\'') {
        Some(rest) => {
            let mut out = String::new();
            let mut rest = rest;
            loop {
                let Some(end) = rest.find('\'') else { return false };
                out.push_str(&rest[..end]);
                rest = &rest[end + 1..];
                match rest.strip_prefix("\\''") {
                    Some(more) => {
                        out.push('\'');
                        rest = more;
                    }
                    None => break out,
                }
            }
        }
        None => line.split_whitespace().next().unwrap_or_default().to_owned(),
    };
    Path::new(&program).is_file()
}

#[cfg(test)]
mod companion_tests {
    use super::wrapper_runs;

    #[test]
    fn a_baude_command_counts_only_if_its_program_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("it's here/emission-gpui");
        std::fs::create_dir_all(there.parent().unwrap()).unwrap();
        std::fs::write(&there, b"").unwrap();
        let quoted = format!("'{}'", there.display().to_string().replace('\'', "'\\''"));
        assert!(wrapper_runs(&format!("#!/bin/sh\n# baude: emission\nexec {quoted} \"$@\"\n")));
        let gone = dir.path().join("pruned/emission-gpui");
        assert!(!wrapper_runs(&format!("#!/bin/sh\n# baude: emission\nexec '{}' \"$@\"\n", gone.display())));
        assert!(!wrapper_runs("#!/bin/sh\n# baude: emission\n"));
    }
}

#[cfg(test)]
mod subagent_files {
    use super::*;

    #[test]
    fn a_network_chats_subagents_are_read_as_far_as_each_has_come() {
        // (P108: the subagents op, read again from where the head has each)
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("chat.jsonl");
        fs::write(&transcript, "{}\n").unwrap();
        let subs = dir.path().join("chat/subagents");
        fs::create_dir_all(&subs).unwrap();
        fs::write(subs.join("agent-1.jsonl"), "{\"a\":1}\n{\"a\":2}\n").unwrap();
        fs::write(subs.join("agent-1.meta.json"), "{\"name\":\"x\"}").unwrap();
        fs::write(subs.join(".hidden.jsonl"), "{}\n").unwrap();
        fs::write(subs.join("notes.txt"), "no").unwrap();
        let got = read_subagents(Some(&transcript), None, false, &BTreeMap::new(), Some(1 << 20));
        let files = got.files.unwrap();
        let names: Vec<_> = files.iter().map(|f| f.name.clone().unwrap()).collect();
        assert_eq!(names, ["agent-1.jsonl", "agent-1.meta.json"]);
        let data = STANDARD.decode(files[0].data.clone().unwrap()).unwrap();
        assert_eq!(data, b"{\"a\":1}\n{\"a\":2}\n");
        assert_eq!(got.more, Some(false));
        // (had whole already: nothing sent again)
        let mtime = mtime_ns(&fs::metadata(subs.join("agent-1.meta.json")).unwrap());
        let have = BTreeMap::from([
            ("agent-1.jsonl".to_owned(), vec![json!(16)]),
            ("agent-1.meta.json".to_owned(), vec![json!(12), json!(mtime)]),
        ]);
        let again = read_subagents(Some(&transcript), None, false, &have, Some(1 << 20)).files.unwrap();
        assert!(again.iter().all(|f| f.data.as_deref() == Some("")), "{:?}", again.iter().map(|f| &f.data).collect::<Vec<_>>());
        // (one asked for by name: it alone, however much the others hold, read on from where the head has it)
        fs::write(subs.join("agent-0.jsonl"), "{\"b\":1}\n".repeat(1000)).unwrap();
        let one = |name: &str, have: &BTreeMap<String, Vec<Value>>| read_subagents(Some(&transcript), Some(name), false, have, Some(20));
        let got = one("agent-1.jsonl", &BTreeMap::new());
        let files = got.files.unwrap();
        assert_eq!(files.iter().map(|f| f.name.as_deref().unwrap()).collect::<Vec<_>>(), ["agent-1.jsonl"]);
        assert_eq!((files[0].data.as_deref(), got.more), (Some(STANDARD.encode(b"{\"a\":1}\n{\"a\":2}\n").as_str()), Some(false)));
        let on = one("agent-1.jsonl", &BTreeMap::from([("agent-1.jsonl".to_owned(), vec![json!(8)])])).files.unwrap();
        assert_eq!(on[0].data.as_deref(), Some(STANDARD.encode(b"{\"a\":2}\n").as_str()));
        for none in ["agent-2.jsonl", "../../chat.jsonl", ".hidden.jsonl", ""] {
            assert!(one(none, &BTreeMap::new()).files.unwrap().is_empty(), "{none}");
        }
        // (what each is, for a list: the meta.json files alone, and only those that have changed)
        let metas = |have: &BTreeMap<String, Vec<Value>>| {
            let got = read_subagents(Some(&transcript), None, true, have, Some(1 << 20)).files.unwrap();
            got.into_iter().map(|f| (f.name.unwrap(), f.data.unwrap())).collect::<Vec<_>>()
        };
        assert_eq!(metas(&BTreeMap::new()), [("agent-1.meta.json".to_owned(), STANDARD.encode("{\"name\":\"x\"}"))]);
        assert!(metas(&have).is_empty());
        // (its transcript as a chat's is: the end of it, whole lines and where they start; only a file of its folder)
        let file = subagent_file(&transcript, "agent-1.jsonl").unwrap();
        let end = read_lines(Some(&file), Some(-9), Some(9), false);
        let at = |n: &Option<baude_wire::Integer>| n.as_ref().and_then(|n| n.as_i64());
        assert_eq!((at(&end.offset), at(&end.next), at(&end.size)), (Some(7), Some(16), Some(16)));
        let all = read_lines(Some(&file), Some(-9000), Some(9000), false);
        assert_eq!((at(&all.offset), at(&all.next)), (Some(0), Some(16)));
        for none in ["agent-2.jsonl", "../../chat.jsonl", ".hidden.jsonl", "agent-1.meta.json", ""] {
            assert!(subagent_file(&transcript, none).is_none(), "{none}");
        }
        // (what the lines before there say it's done)
        let said = |tokens: u64, second: u32| format!("{{\"type\":\"assistant\",\"timestamp\":\"2026-01-01T10:00:{second:02}.000Z\",\"message\":{{\"usage\":{{\"output_tokens\":{tokens}}},\"content\":[{{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"Bash\",\"input\":{{}}}}]}}}}\n");
        let lines = [said(5, 1), said(7, 3), said(9, 8)];
        fs::write(subs.join("agent-1.jsonl"), lines.concat()).unwrap();
        let counted = |before: usize| {
            let done = count_subagent(Some(&transcript), "agent-1.jsonl", before as u64).files.unwrap().remove(0).done.unwrap();
            (at(&done.tool_uses), at(&done.total_tokens), at(&done.last).zip(at(&done.first)).map(|(last, first)| last - first))
        };
        assert_eq!(counted(0), (Some(0), Some(0), None));
        assert_eq!(counted(lines[0].len() + lines[1].len()), (Some(2), Some(7), Some(2000)));
        assert_eq!(counted(1 << 20), (Some(3), Some(9), Some(7000)));
        // (a chat with none: none)
        assert!(count_subagent(None, "agent-1.jsonl", 9).files.unwrap().is_empty());
        assert!(read_subagents(None, None, false, &BTreeMap::new(), Some(1)).files.unwrap().is_empty());
    }
}


#[cfg(test)]
mod listed_size {
    use super::*;

    #[test]
    fn a_chat_is_listed_at_its_size_before_its_transcripts_read() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        let transcript = dir.join("long.jsonl");
        fs::write(&transcript, "{\"type\":\"summary\",\"summary\":\"Long\"}\n").unwrap();
        fs::create_dir(dir.join("sessions")).unwrap();
        for (id, path) in [("long", Some(&transcript)), ("new", None)] {
            let meta = serde_json::json!({"id": id, "cwd": "/", "cli_id": id, "created": 1.0, "path": path});
            fs::write(session_file(dir, id), meta.to_string()).unwrap();
        }
        let mut sessions = load_sessions(dir);
        let stat = |session: &Session| session.scan.stat().map(|(size, _)| size);
        let size = fs::metadata(&transcript).unwrap().len();
        assert_eq!((stat(&sessions["long"]), stat(&sessions["new"])), (Some(size), None));
        // (grown, then read: as it is now)
        fs::write(&transcript, "{\"type\":\"summary\",\"summary\":\"Longer than it was\"}\n").unwrap();
        let long = sessions.get_mut("long").unwrap();
        long.rescan(dir).unwrap();
        assert_eq!(stat(long), Some(fs::metadata(&transcript).unwrap().len()));
        // (its transcript gone: nothing)
        fs::remove_file(&transcript).unwrap();
        long.rescan(dir).unwrap();
        assert_eq!(stat(long), None);
    }
}
