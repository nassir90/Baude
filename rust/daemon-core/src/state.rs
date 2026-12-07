#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::atomic;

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

#[cfg(unix)]
pub(crate) fn uid() -> u32 {
    // getuid takes no arguments and has no failure mode.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
#[allow(dead_code)]
pub(crate) fn uid() -> u32 {
    0
}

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

pub(crate) fn own_dir(path: &Path) -> io::Result<()> {
    mkdir(path)?;
    let stat = fs::symlink_metadata(path)?;
    #[cfg(unix)]
    {
        if !stat.is_dir() || stat.uid() != uid() {
            return Err(io::Error::other(format!(
                "{} isn't a folder of this user's own",
                path.display()
            )));
        }
        if stat.mode() & 0o077 != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(not(unix))]
    {
        if !stat.is_dir() {
            return Err(io::Error::other(format!(
                "{} isn't a folder of this user's own",
                path.display()
            )));
        }
    }
    Ok(())
}

/// An OS error as Python's str(OSError) says it: "[Errno 2] No such file or directory: 'path'".
pub(crate) fn os_text(error: &io::Error, path: Option<&Path>) -> String {
    let Some(code) = error.raw_os_error() else {
        return error.to_string();
    };
    let said = error.to_string();
    let said = said
        .strip_suffix(&format!(" (os error {code})"))
        .unwrap_or(&said);
    match path {
        Some(path) => format!("[Errno {code}] {said}: '{}'", path.display()),
        None => format!("[Errno {code}] {said}"),
    }
}

/// The error with Python's wording, its kind kept.
pub(crate) fn os_error(error: io::Error, path: &Path) -> io::Error {
    io::Error::new(error.kind(), os_text(&error, Some(path)))
}

/// The name of the OSError subclass Python raises for an error.
pub(crate) fn os_error_name(error: &io::Error) -> &'static str {
    #[cfg(unix)]
    match error.raw_os_error() {
        Some(libc::ENOENT) => return "FileNotFoundError",
        Some(libc::EEXIST) => return "FileExistsError",
        Some(libc::EACCES | libc::EPERM) => return "PermissionError",
        Some(libc::EISDIR) => return "IsADirectoryError",
        Some(libc::ENOTDIR) => return "NotADirectoryError",
        Some(libc::ECONNREFUSED) => return "ConnectionRefusedError",
        Some(libc::ECONNRESET) => return "ConnectionResetError",
        Some(libc::EPIPE) => return "BrokenPipeError",
        Some(libc::ETIMEDOUT) => return "TimeoutError",
        Some(libc::ECHILD) => return "ChildProcessError",
        Some(libc::EINTR) => return "InterruptedError",
        _ => {}
    }
    match error.kind() {
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        io::ErrorKind::ConnectionRefused => "ConnectionRefusedError",
        io::ErrorKind::ConnectionReset => "ConnectionResetError",
        io::ErrorKind::BrokenPipe => "BrokenPipeError",
        io::ErrorKind::TimedOut => "TimeoutError",
        io::ErrorKind::Interrupted => "InterruptedError",
        _ => "OSError",
    }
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

/// Where installers put commands, put after PATH's own as Python's baudelib does at import: a host started by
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

/// The machine's name, as Python's socket.gethostname() says it (no `hostname` program: a PATH without one too).
pub(crate) fn hostname() -> String {
    crate::platform::hostname()
}

pub(crate) fn read_json(path: &Path) -> Option<Value> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

/// value written as Python's json.dumps(value) writes it (links, pins, endpoints).
pub(crate) fn write_json(path: &Path, value: &Value) -> io::Result<()> {
    atomic::write_json(path, value, None, atomic::Options::default()).map(drop)
}

/// value written as Python's json.dumps(value, indent=1) writes it (sessions, server.json, senders).
pub(crate) fn write_json_indented(path: &Path, value: &Value) -> io::Result<()> {
    atomic::write_json(path, value, Some(1), atomic::Options::default()).map(drop)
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

pub(crate) fn id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        (1..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    })
}

pub(crate) fn new_id() -> String {
    Uuid::new_v4().to_string()
}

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
        Some(path) => home().join(path),
        None if path == "~" => home(),
        None => PathBuf::from(path),
    }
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
    pub meta: Value,
    pub viewers: BTreeMap<u64, bool>,
    pub allowed: BTreeSet<String>,
    pub environment: BTreeMap<String, String>,
    pub process: Option<super::agent::Agent>,
    pub busy: bool,
    /// When its turn going on began (Python's turn_began: autofix's).
    pub turn_began: Option<f64>,
    pub asks: BTreeMap<String, Value>,
    pub ask_due: BTreeMap<String, Instant>,
    pub answerers: BTreeSet<u64>,
    pub answerer_left: Option<Instant>,
    pub routes: BTreeMap<String, (u64, Value)>,
    pub init: Vec<(u64, Value)>,
    pub attached: bool,
    pub deleting: Option<(u64, Value)>,
    pub track: crate::track::Track,
    pub queue_held: bool,
    /// Its queue kept past a turn a revert stopped (hostqueue's queue_left): sent at the next turn's end or a send-now.
    pub queue_left: bool,
    /// Its agent sent a follow-up at the turn going on (not one the host keeps): one more turn of its own to come.
    pub sent_at_turn: bool,
    /// A remote Bot's Home.md, fetched for its child before its agent starts (prefetch_bot_memory).
    pub remote_bot_memory: Option<String>,
    /// At its browser's tools now (Emission's: what its browser glows for), and whose call's begun (None: its own,
    /// else a subagent's Agent call id): serverstate's acting, acting_by.
    pub acting: bool,
    pub acting_by: BTreeMap<Option<String>, bool>,
    /// Its agent streams what it writes (text come whole after is what was streamed already).
    pub streamed: bool,
    /// Its turn's latest tool calls in plain words ({text, at}, the newest last): Inbox Running's lines (#492).
    pub doing: Vec<Value>,
    /// What its turn's tools looked at: browser, terminal ({at, id?}), Running's pictures (#492).
    pub peeks: BTreeMap<String, Value>,
    pub scan: TranscriptInfo,
    /// The request id of the host's own get_context_usage still unanswered.
    pub context_route: Option<String>,
    /// Renames its claude was asked to make: route id -> (connection, request, title, when it's done without it).
    pub renames: BTreeMap<String, (u64, Value, String, Instant)>,
}

impl Session {
    /// What its turn's tools looked at, of this turn (peek's).
    pub fn this_turns_peeks(&self) -> BTreeMap<String, Value> {
        self.peeks
            .iter()
            .filter(|(_, v)| v["at"].as_f64().unwrap_or(0.0) >= self.turn_began.unwrap_or(0.0))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    pub fn session_id(&self) -> &str {
        self.meta["id"].as_str().expect("validated session ID")
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        if ["ephemeral", "draft", "listed_only"]
            .iter()
            .any(|k| self.meta[k] == true)
        {
            return Ok(());
        }
        write_json_indented(&session_file(dir, self.session_id()), &self.meta)
    }

    pub fn transcript(&self, dir: &Path) -> Option<PathBuf> {
        self.transcript_finder(dir).find()
    }

    /// Where to look for its transcript, taken under the lock and looked for (find) off it.
    pub(crate) fn transcript_finder(&self, dir: &Path) -> TranscriptFinder {
        if self.keeps_transcript() {
            let path = dir
                .join("transcripts")
                .join(format!("{}.jsonl", self.session_id()));
            return TranscriptFinder::Kept(path);
        }
        TranscriptFinder::Agent {
            path: self.meta["path"].as_str().map(PathBuf::from),
            cli_id: id(&self.meta["cli_id"])
                .unwrap_or(self.session_id())
                .to_owned(),
        }
    }

    /// Its title as the listing gives it: its own, its transcript's, else its prompt cut at 90.
    pub(crate) fn title(&self) -> Value {
        let prompt = tidy(self.meta["prompt"].as_str().unwrap_or_default(), 90);
        let info_title = self.scan.title();
        json!(
            text(&self.meta["title"])
                .or(info_title.as_deref())
                .or_else(|| (!prompt.is_empty()).then_some(prompt.as_str()))
        )
    }

    pub fn keeps_transcript(&self) -> bool {
        self.meta["model"]
            .as_str()
            .is_some_and(|model| model.contains('/'))
    }

    pub fn rescan(&mut self, dir: &Path) -> io::Result<()> {
        let path = self.transcript(dir);
        if !self.keeps_transcript()
            && let Some(path) = path.as_ref()
            && self.meta["path"] != json!(path)
        {
            self.meta["path"] = json!(path);
            self.save(dir)?;
        }
        let stat = path.as_ref().and_then(|path| fs::metadata(path).ok());
        self.scan.read(path.as_deref(), stat.as_ref());
        Ok(())
    }

    /// Bash and PowerShell calls running, oldest first; a call waiting on its own permission ask hasn't started.
    pub fn running_commands(&self) -> Vec<Value> {
        let asked: Vec<&Value> = self
            .asks
            .values()
            .map(|ask| &ask["request"]["tool_use_id"])
            .collect();
        self.track.commands(&asked)
    }

    pub fn listing(&self, dir: &Path) -> Value {
        let path = if self.keeps_transcript() {
            self.transcript(dir)
        } else {
            self.meta["path"]
                .as_str()
                .map(PathBuf::from)
                .filter(|path| path.is_file())
        };
        let info = &self.scan;
        let bot = &self.meta["bot"];
        let bot_of = &self.meta["bot_of"];
        let bot_name = text(&bot["name"]);
        let browser = if let Some(profile) = text(&self.meta["browser_profile"]) {
            json!({"id": format!("profile:{profile}"), "name": profile})
        } else if let Some(name) = bot_name {
            json!({"id": self.session_id(), "name": name})
        } else if bot_of.is_object() {
            json!({"id": bot_of["id"], "name": bot_of["name"]})
        } else {
            json!({"id": "chats", "name": "Chats"})
        };
        let title = self.title();
        let mut context = self.meta["context_usage"].clone();
        if let Some(context) = context.as_object_mut() {
            context.shift_remove("categories");
        }
        if context["maxTokens"].as_i64().unwrap_or(0) <= 0 && context["showWithoutLimit"] != true {
            context = Value::Null;
        }
        let account = crate::accounts::listed(&self.meta);
        let listed = crate::tasks::listed(self.session_id(), truthy(&self.meta["bot"]));
        let mut listing = json!({
            "title": title, "created": info.born.zip(self.meta["created"].as_f64()).map(|(born, created)| json!(born.min(created))).unwrap_or_else(|| self.meta["created"].clone()),
            "said": info.said.or(self.meta["said"].as_f64()).map(|said| json!(said.max(self.meta["said"].as_f64().unwrap_or(0.0)))).unwrap_or_else(|| self.meta["created"].clone()),
            "updated": info.signature.map(|(_, _, _, time)| json!(time as f64 / 1e9)).unwrap_or_else(|| self.meta["created"].clone()),
            "size": info.signature.map_or(0, |(_, _, size, _)| size),
            "state": if self.process.is_none() {"stopped"} else if !self.asks.is_empty() {"waiting"} else if self.busy {"working"} else {"idle"},
            "prompts": info.prompts, "transcript": path,
            "subagents": subagents(path.as_deref().filter(|_| !self.keeps_transcript())).values().map(|st| mtime_ns(st)).max().unwrap_or(0),
            "commands": self.running_commands(), "running_tasks": self.track.running_tasks(), "task_asks": listed.0, "task_runs": listed.1, "autofix": crate::autofix::listing(&self.meta["autofix"]),
            "acting": self.acting && self.busy && self.asks.is_empty(),
            "doing": if self.busy && self.asks.is_empty() {
                self.doing.iter().filter(|d| d["at"].as_f64().unwrap_or(0.0) >= self.turn_began.unwrap_or(0.0)).cloned().collect()
            } else { vec![] },
            "peeks": if self.busy && self.asks.is_empty() {
                self.this_turns_peeks().into_keys().collect()
            } else { vec![] }, "on_phone": crate::phones::on_phone(self.session_id()), "elsewhere": false, "account": account.0,
            "account_gone": account.1, "account_disabled": account.2, "account_exhausted": crate::hostresume::listed(dir, &self.meta).0, "account_resets": crate::hostresume::listed(dir, &self.meta).1,
            "context": context, "bot": bot_name.map(|name| json!({"name": name, "since": bot["since"], "picture": fs::metadata(bot_dir(dir,&self.meta).join("picture")).ok().map(|st| mtime(&st))})),
            "rotated": if bot_name.is_some() {self.meta["rotated"].clone()} else {Value::Null},
            "browser": browser, "held": self.meta["held"].as_array().cloned().unwrap_or_default(),
            "senders": self.meta["senders"].as_u64().unwrap_or(0), "always_allow": self.allowed,
            "asks": self.asks.values().map(|msg| json!({"request_id":msg["request_id"],"tool":msg["request"]["tool_name"],"input":msg["request"]["input"]})).collect::<Vec<_>>(),
        });
        for field in [
            "id",
            "cwd",
            "model",
            "effort",
            "mode",
            "group",
            "cli_id",
            "written",
            "cut",
            "fork_from",
            "spawned_by",
            "bot_of",
            "bot_child_archive_at",
            "task_run",
            "start_key",
            "resume_at",
            "ended",
            "seen",
        ] {
            listing[field] = self.meta[field].clone();
        }
        for field in ["archived", "draft", "fast", "desktop"] {
            listing[field] = json!(truthy(&self.meta[field]));
        }
        listing["held"] = self.meta["held"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|h| json!({"id":h["id"],"text":h["text"],"shown":h["shown"],"sender":h["sender"],"at":h["at"]}))
            .collect();
        listing["asks"] = self
            .asks
            .iter()
            .map(|(rid, msg)| json!({"request_id":rid,"tool":msg["request"]["tool_name"],"input":shown(&msg["request"]["input"], 0)}))
            .collect();
        // Python's key order: heads number ids in the order they're first seen.
        let mut listing = listing.as_object().cloned().unwrap_or_default();
        let mut ordered = serde_json::Map::new();
        for key in LISTING_ORDER {
            if let Some(value) = listing.shift_remove(*key) {
                ordered.insert((*key).to_owned(), value);
            }
        }
        ordered.extend(listing);
        Value::Object(ordered)
    }
}

/// A session listing's keys, in the order Python's Session.listing gives them.
const LISTING_ORDER: &[&str] = &[
    "id",
    "title",
    "cwd",
    "model",
    "effort",
    "fast",
    "mode",
    "group",
    "created",
    "said",
    "updated",
    "size",
    "state",
    "prompts",
    "cli_id",
    "transcript",
    "archived",
    "draft",
    "written",
    "subagents",
    "commands",
    "running_tasks",
    "cut",
    "bot",
    "rotated",
    "task_asks",
    "task_runs",
    "autofix",
    "acting",
    "doing",
    "peeks",
    "context",
    "on_phone",
    "fork_from",
    "spawned_by",
    "bot_of",
    "browser",
    "bot_child_archive_at",
    "task_run",
    "desktop",
    "elsewhere",
    "start_key",
    "account",
    "account_gone",
    "account_disabled",
    "account_exhausted",
    "account_resets",
    "resume_at",
    "held",
    "senders",
    "always_allow",
    "ended",
    "seen",
    "asks",
];

/// An ask's input as a listing shows it: long strings cut short, deep or long things summed up.
fn shown(value: &Value, depth: usize) -> Value {
    const ASK_SHOWN: usize = 400;
    match value {
        Value::String(s) if s.chars().count() > ASK_SHOWN => {
            json!(s.chars().take(ASK_SHOWN).chain(['…']).collect::<String>())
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

/// An agent's context count as it's kept: None for one with neither a window nor a wish to be shown without one.
pub(crate) fn context_kept(usage: &Value) -> Option<Value> {
    let usage = usage.as_object()?;
    let total = usage
        .get("maxTokens")
        .filter(|t| t.is_i64() || t.is_u64())
        .filter(|t| t.as_f64().unwrap_or(0.0) > 0.0)
        .cloned();
    let show = usage.get("showWithoutLimit").is_some_and(truthy);
    if total.is_none() && !show {
        return None;
    }
    let used = usage
        .get("totalTokens")
        .filter(|t| t.is_i64() || t.is_u64())
        .cloned();
    let categories: Vec<Value> = usage
        .get("categories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c["name"].is_string() && (c["tokens"].is_null() || c["tokens"].is_number()))
        .map(|c| {
            json!({"name": c["name"], "tokens": c["tokens"].as_f64().unwrap_or(0.0) as i64,
                   "kind": if c["kind"].is_string() { c["kind"].clone() } else { Value::Null }})
        })
        .collect();
    Some(
        json!({"totalTokens": used, "maxTokens": total, "showWithoutLimit": show, "categories": categories}),
    )
}

/// Python's truthiness, for fields a head may send as any JSON.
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
            let meta = read_json(&entry.path())?;
            let sid = id(&meta["id"])?.to_owned();
            Some((
                sid,
                Session {
                    meta,
                    ..Session::default()
                },
            ))
        })
        .collect()
}

pub(crate) fn session_file(dir: &Path, sid: &str) -> PathBuf {
    dir.join("sessions").join(format!("{sid}.json"))
}

pub(crate) fn bot_dir(dir: &Path, meta: &Value) -> PathBuf {
    if meta["shared"] == true {
        // (the host's Shared notebook, laid out as a Bot's docs are: shared.rs)
        return dir.join("shared");
    }
    if let Some(folder) = meta["bot_folder"].as_str().filter(|f| {
        let mut parts = Path::new(f).components();
        matches!(parts.next(), Some(std::path::Component::Normal(_))) && parts.next().is_none()
    }) {
        return dir.join("bots").join(folder);
    }
    dir.join("bots")
        .join(meta["id"].as_str().unwrap_or_default())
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

fn mtime(st: &fs::Metadata) -> f64 {
    crate::platform::mtime(st)
}

fn mtime_ns(st: &fs::Metadata) -> i128 {
    crate::platform::mtime_ns(st)
}

#[derive(Default)]
pub(crate) struct TranscriptInfo {
    signature: Option<(u64, u64, u64, i128)>,
    offset: u64,
    /// What its records name it: a custom title (a rename), an agent name, a terminal claude's summary.
    title: Option<String>,
    agent_name: Option<String>,
    summary: Option<String>,
    first_prompt: Option<String>,
    last_prompt: Option<String>,
    prompts: usize,
    born: Option<f64>,
    said: Option<f64>,
}

impl TranscriptInfo {
    /// Its title as Python's transcripts.scan_session gives it: a rename, else an agent name, else a summary, else
    /// its first (or last) prompt, plain and cut at 90.
    pub(crate) fn title(&self) -> Option<String> {
        if let Some(t) = self
            .title
            .as_ref()
            .or(self.agent_name.as_ref())
            .or(self.summary.as_ref())
        {
            return Some(t.clone());
        }
        let first = clean_prompt(
            self.first_prompt
                .as_deref()
                .or(self.last_prompt.as_deref())
                .unwrap_or_default(),
        );
        let first = plain(&first.split_whitespace().collect::<Vec<_>>().join(" "));
        if first.is_empty() {
            return None;
        }
        let cut: String = first.chars().take(90).collect();
        Some(if first.chars().count() > 90 {
            cut + "…"
        } else {
            cut
        })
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
        let Ok(file) = File::open(path) else { return };
        if self
            .signature
            .is_some_and(|(sdev, inode, len, _)| (sdev, inode) != (dev, ino) || len >= stat.len())
        {
            *self = Self::default();
        }
        let mut file = BufReader::new(file);
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut line = Vec::new();
        loop {
            line.clear();
            let Ok(size) = file.read_until(b'\n', &mut line) else {
                break;
            };
            if size == 0 || !line.ends_with(b"\n") {
                break;
            }
            self.offset += size as u64;
            let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };

            if value["isSidechain"] == true {
                continue;
            }
            let named = |key: &str| text(&value[key]).map(str::to_owned);
            match value["type"].as_str().unwrap_or_default() {
                "custom-title" => self.title = named("customTitle").or(self.title.take()),
                "agent-name" => self.agent_name = named("agentName").or(self.agent_name.take()),
                "last-prompt" => self.last_prompt = named("lastPrompt").or(self.last_prompt.take()),
                "summary" => self.summary = named("summary").or(self.summary.take()),
                _ => {}
            }
            if let Some(when) = value["timestamp"]
                .as_str()
                .and_then(|time| time.parse::<jiff::Timestamp>().ok())
            {
                let when = when.as_second() as f64 + f64::from(when.subsec_nanosecond()) / 1e9;
                self.born.get_or_insert(when);
                self.said = Some(self.said.unwrap_or(when).max(when));
            }
            if is_prompt(&value) {
                self.prompts += 1;
                if self.first_prompt.is_none() {
                    self.first_prompt = Some(command_text(
                        &prompt_texts(&value["message"]["content"])
                            .into_iter()
                            .next()
                            .unwrap_or_default(),
                    ));
                }
            }
        }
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

/// The parts of a user message the person wrote (Python's _prompt_texts): text blocks, leading reminders taken off,
/// injected text left out.
fn prompt_texts(content: &Value) -> Vec<String> {
    let texts: Vec<&str> = match content {
        Value::String(s) => vec![s.as_str()],
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .map(|b| b["text"].as_str().unwrap_or_default())
            .collect(),
        _ => Vec::new(),
    };
    texts
        .into_iter()
        .map(strip_reminders)
        .filter(|t| {
            !t.trim().is_empty() && !NOT_TYPED.iter().any(|n| t.trim_start().starts_with(n))
        })
        .map(str::to_owned)
        .collect()
}

/// Text without the <system-reminder> blocks put before it.
fn strip_reminders(text: &str) -> &str {
    let mut rest = text;
    loop {
        let t = rest.trim_start();
        let Some(after) = t.strip_prefix("<system-reminder>") else {
            return if std::ptr::eq(rest, text) { text } else { t };
        };
        let Some(end) = after.find("</system-reminder>") else {
            return if std::ptr::eq(rest, text) { text } else { t };
        };
        rest = &after[end + "</system-reminder>".len()..];
    }
}

/// A user record the person typed (Python's _is_prompt).
fn is_prompt(rec: &Value) -> bool {
    if rec["type"] != "user"
        || truthy(&rec["isMeta"])
        || truthy(&rec["isSidechain"])
        || truthy(&rec["isCompactSummary"])
    {
        return false;
    }
    let content = &rec["message"]["content"];
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    if blocks.iter().any(|c| c["type"] == "tool_result") {
        return false;
    }
    !prompt_texts(content).is_empty() || blocks.iter().any(|c| c["type"] == "image")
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

/// Paste wrappers taken off (Python's clean_prompt).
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

/// Markdown marks taken out, as titles are plain text: **, __, `, ~~ anywhere, a heading's #s at the start.
fn plain(text: &str) -> String {
    let text = if text.starts_with('#') {
        text.trim_start_matches('#').trim_start()
    } else {
        text
    };
    text.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .replace("~~", "")
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn a_transcripts_title_is_pythons() {
        let mut info = TranscriptInfo::default();
        info.first_prompt = Some(command_text(
            &prompt_texts(&serde_json::json!([
                {"type": "text", "text": "<system-reminder>x</system-reminder>\n## **list**   the <pasted_content id=1>files</pasted_content>"}
            ]))[0],
        ));
        assert_eq!(info.title().as_deref(), Some("list the files"));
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

fn chunk_limit(limit: &Value) -> u64 {
    limit
        .as_i64()
        .filter(|n| *n != 0)
        .unwrap_or(1 << 20)
        .clamp(4096, 16 << 20) as u64
}

pub(crate) fn read_lines(path: Option<&Path>, offset: &Value, limit: &Value) -> Value {
    let read = || -> io::Result<Value> {
        let mut file = File::open(path.ok_or_else(|| io::Error::other("no transcript"))?)?;
        let size = file.metadata()?.len();
        let offset = if offset.as_i64().is_some_and(|n| n < 0) {
            return Err(io::Error::other("negative offset"));
        } else {
            offset.as_u64().filter(|at| *at <= size).unwrap_or(0)
        };
        file.seek(SeekFrom::Start(offset))?;
        let mut data = Vec::new();
        let chunk = chunk_limit(limit);
        loop {
            let start = data.len();
            (&mut file).take(chunk).read_to_end(&mut data)?;
            if data.len() == start || data[start..].contains(&b'\n') || data.len() >= (64 << 20) {
                break;
            }
        }
        data.truncate(data.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1));
        Ok(
            json!({"offset": offset, "next": offset + data.len() as u64, "size": size, "data": STANDARD.encode(data)}),
        )
    };
    read().unwrap_or_else(|_| json!({"offset": 0, "next": 0, "size": 0, "data": ""}))
}

pub(crate) fn read_subagents(path: Option<&Path>, have: &Value, limit: &Value) -> Value {
    let Some(path) = path else {
        return json!({"files": [], "more": false});
    };
    let mut room = chunk_limit(limit) as i64;
    let mut files = Vec::new();
    let mut more = false;
    for (name, stat) in subagents(Some(path)) {
        let file = subagent_dir(path).join(&name);
        let offset = have[&name][0].as_u64().unwrap_or_default();
        let size = stat.len();
        let mtime = json!(mtime_ns(&stat));
        let lines = name.ends_with(".jsonl");
        let changed = offset != size || (!lines && have[&name][1] != mtime);
        if changed && room <= 0 {
            more = true;
            break;
        }
        let mut part = json!({"name": name, "size": size, "mtime": mtime, "offset": offset, "next": offset, "data": ""});
        if changed && lines {
            let got = read_lines(
                Some(&file),
                &json!(if offset < size { offset } else { 0 }),
                &json!(room),
            );
            for field in ["offset", "next", "data"] {
                part[field] = got[field].clone();
            }
            part["size"] = json!(size.max(got["size"].as_u64().unwrap_or(0)));
            room -= got["next"].as_i64().unwrap_or(0) - got["offset"].as_i64().unwrap_or(0);
            more |= got["data"] != "" && got["next"].as_u64() < got["size"].as_u64();
        } else if changed {
            let mut data = Vec::new();
            if File::open(file)
                .and_then(|file| file.take(16 << 20).read_to_end(&mut data))
                .is_err()
            {
                continue;
            }
            part["offset"] = json!(0);
            part["next"] = json!(data.len());
            room -= data.len() as i64;
            part["data"] = json!(STANDARD.encode(data));
        }
        files.push(part);
    }
    json!({"files": files, "more": more})
}
