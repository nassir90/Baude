//! What lets a Bot reach this process's terminals (baudelib/multiplexlink.py and multiplexterm.Terminals): a Unix
//! socket of this process's own (`<runtime>/multiplex/<pid>.sock`), a request a line of JSON, its answer a line of
//! JSON. The host process (Python's or Rust's) passes a Bot's terminal tools on to it. A terminal's id is this
//! process's pid and its number here ("4711.2"), so a request finds its process by the id alone.
//!
//! The socket is served on a thread; each request goes to the frontend as a [`Call`] to answer on its own thread,
//! where its terminals are. What a request reads and how long it waits are worked out here once, over [`Screen`],
//! which each frontend's terminal (VTE's, alacritty_terminal's) gives.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use regex::Regex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::mpsc::UnboundedSender;

use super::keys::key_bytes;

/// No output this long: what was typed has had its answer, as far as a Bot is told.
pub const SETTLE: Duration = Duration::from_millis(400);
/// And no longer waited for, after typing.
pub const SETTLE_MOST: Duration = Duration::from_secs(5);
/// Lines read at once, the screen's and those above it.
pub const READ_MOST: i64 = 2000;
/// A wait's longest.
pub const WAIT_MOST_S: f64 = 120.0;
/// Lines kept above the screen.
pub const SCROLLBACK: i64 = 10000;

/// The folder the processes' sockets are in: beside the host process's own, or one of this user's own in /tmp where
/// that is too long a path for a socket.
pub fn folder() -> std::io::Result<PathBuf> {
    let base = crate::connection::runtime_dir()?.join("multiplex");
    let base = if base.join("4194304.sock").as_os_str().len() > 100 {
        let uid = uid();
        PathBuf::from("/tmp").join(format!("multiplex-{uid}"))
    } else {
        own_dir(&crate::connection::runtime_dir()?)?;
        base
    };
    own_dir(&base)?;
    Ok(base)
}

#[cfg(unix)]
fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

#[cfg(not(unix))]
fn uid() -> u32 {
    0
}

/// A folder this user's alone (made if it isn't there).
fn own_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.uid() != uid() {
            return Err(std::io::Error::other(format!(
                "{} isn't a folder of this user's own",
                path.display()
            )));
        }
        if meta.mode() & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

pub fn socket_path(pid: u32) -> std::io::Result<PathBuf> {
    Ok(folder()?.join(format!("{pid}.sock")))
}

#[cfg(unix)]
#[derive(Deserialize)]
#[serde(untagged)]
enum AskReply<Res> {
    Error { error: String },
    Ok(Res),
}

/// msg to the process listening at path: its answer (Err with what went wrong, or what it said did).
#[cfg(unix)]
pub fn ask<Req: Serialize, Res: DeserializeOwned>(
    path: &Path,
    msg: &Req,
    timeout: Duration,
) -> Result<Res, String> {
    let got: AskReply<Res> = crate::lines::ask_typed(path, msg, timeout).map_err(|e| match e.kind() {
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof => {
            "lost the connection to the terminal before it answered".to_string()
        }
        _ => e.to_string(),
    })?;
    match got {
        AskReply::Error { error } => Err(error),
        AskReply::Ok(v) => Ok(v),
    }
}

#[cfg(unix)]
#[derive(Serialize)]
struct InfoReq {
    op: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfoReply {
    pub pid: u32,
    pub app: String,
    #[serde(default)]
    pub opens: bool,
}

#[cfg(unix)]
#[derive(Serialize)]
struct OpenReq<'a> {
    op: &'static str,
    argv: Option<&'a [String]>,
    cwd: &'a Path,
    title: Option<&'a str>,
    show: bool,
}

/// Each process listening here that opens terminals in a window (Multiplex's): its socket.
#[cfg(unix)]
pub fn openers() -> Vec<PathBuf> {
    let Ok(dir) = folder() else { return Vec::new() };
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sock"))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter(|path| {
            if path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<u32>().ok())
                == Some(std::process::id())
            {
                return false;
            }
            match ask::<_, InfoReply>(path, &InfoReq { op: "info" }, Duration::from_secs(3)) {
                Ok(info) => info.opens,
                Err(_) => {
                    if std::os::unix::net::UnixStream::connect(path).is_err() {
                        let _ = std::fs::remove_file(path);
                    }
                    false
                }
            }
        })
        .collect()
}

/// A new tab for argv in cwd in a Multiplex window already running here: true if one took it.
#[cfg(unix)]
pub fn hand_over(argv: Option<&[String]>, cwd: &Path, title: Option<&str>) -> bool {
    let msg = OpenReq {
        op: "open",
        argv,
        cwd,
        title,
        show: true,
    };
    openers()
        .iter()
        .any(|path| ask::<_, serde::de::IgnoredAny>(path, &msg, Duration::from_secs(10)).is_ok())
}

/// One request from a Bot's tools, to answer once.
pub struct Call {
    pub request: Result<Request, String>,
    asked: crate::lines::Asked,
}

impl Call {
    pub fn answer<T: Serialize>(self, reply: &T) {
        self.asked.answer_typed(reply);
    }

    pub fn fail(self, why: impl Into<String>) {
        self.asked.fail(why);
    }
}

/// This process's socket (socket_path), each request to `calls` (parsed). Dropped, the socket is removed.
pub struct Server {
    _lines: crate::lines::Server,
}

impl Server {
    pub fn listen(calls: UnboundedSender<Call>) -> std::io::Result<Self> {
        let (asked_tx, mut asked) = tokio::sync::mpsc::unbounded_channel::<crate::lines::Asked>();
        let lines = crate::lines::Server::listen(
            socket_path(std::process::id())?,
            "multiplex-link",
            asked_tx,
        )?;
        std::thread::Builder::new()
            .name("multiplex-calls".into())
            .spawn(move || {
                while let Some(asked) = asked.blocking_recv() {
                    let request = Request::parse_str(&asked.raw);
                    if calls.send(Call { request, asked }).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { _lines: lines })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotInfo {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Info,
    List {
        query: String,
    },
    Open {
        argv: Option<Vec<String>>,
        cwd: Option<PathBuf>,
        title: Option<String>,
        show: bool,
    },
    Read {
        terminal: String,
        above: i64,
    },
    Type {
        terminal: String,
        text: String,
        enter: bool,
    },
    Key {
        terminal: String,
        bytes: String,
    },
    Wait {
        terminal: String,
        pattern: Option<String>,
        quiet: f64,
        timeout: f64,
    },
    Close {
        terminal: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub op: Op,
    /// The Bot at its tools ({id, name}): the terminal glows, and is kept to read when its program ends.
    pub bot: Option<BotInfo>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ArgvArg {
    List(Vec<String>),
    Invalid(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BotArg {
    Info(BotInfo),
    Other(serde::de::IgnoredAny),
}

#[derive(Default, Deserialize)]
struct RawRequest {
    #[serde(default)]
    op: String,
    #[serde(default)]
    terminal: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    argv: Option<ArgvArg>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    show: Option<bool>,
    #[serde(default)]
    lines_above: Option<i64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    enter: Option<bool>,
    #[serde(default)]
    keys: Option<String>,
    #[serde(default)]
    pattern: Option<String>,
    #[serde(default)]
    quiet: Option<f64>,
    #[serde(default)]
    timeout: Option<f64>,
    #[serde(default)]
    bot: Option<BotArg>,
}

impl Request {
    pub fn parse_str(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let msg: RawRequest = serde_json::from_str(if trimmed.is_empty() { "{}" } else { trimmed })
            .map_err(|e| e.to_string())?;
        let terminal = || {
            msg.terminal
                .clone()
                .ok_or_else(|| "no terminal given (list_terminals: the ones there are)".to_string())
        };
        let op = match msg.op.as_str() {
            "info" => Op::Info,
            "list" => Op::List {
                query: msg.query.unwrap_or_default().trim().to_string(),
            },
            "open" => {
                let argv = match msg.argv {
                    None => msg.command.map(|c| {
                        let shell = std::env::var("SHELL")
                            .ok()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("/bin/sh".into());
                        vec![shell, "-lc".into(), c]
                    }),
                    Some(ArgvArg::List(items)) => Some(items),
                    Some(ArgvArg::Invalid(_)) => return Err("argv is a list of strings".into()),
                };
                let argv = argv.filter(|a| !a.is_empty());
                let cwd = msg
                    .cwd
                    .filter(|c| !c.is_empty())
                    .map(|c| expand_home(&c));
                if let Some(cwd) = &cwd
                    && !cwd.is_dir()
                {
                    return Err(format!("no folder {}", cwd.display()));
                }
                Op::Open {
                    argv,
                    cwd,
                    title: msg.title,
                    show: msg.show.unwrap_or(false),
                }
            }
            "read" => Op::Read {
                terminal: terminal()?,
                above: msg.lines_above.unwrap_or(0),
            },
            "type" => {
                let text = msg.text.ok_or("type needs text")?;
                Op::Type {
                    terminal: terminal()?,
                    text,
                    enter: msg.enter.unwrap_or(false),
                }
            }
            "key" => {
                let keys = msg
                    .keys
                    .filter(|k| !k.trim().is_empty())
                    .ok_or("key needs keys")?;
                let mut bytes = String::new();
                for k in keys.split_whitespace() {
                    bytes.push_str(&key_bytes(k)?);
                }
                Op::Key {
                    terminal: terminal()?,
                    bytes,
                }
            }
            "wait" => {
                let pattern = msg.pattern.filter(|p| !p.is_empty());
                if let Some(p) = &pattern {
                    Regex::new(p).map_err(|e| format!("pattern: {e}"))?;
                }
                let quiet = msg
                    .quiet
                    .filter(|n| *n != 0.0)
                    .unwrap_or(if pattern.is_some() { 0.0 } else { 2.0 });
                let timeout = msg
                    .timeout
                    .filter(|n| *n != 0.0)
                    .unwrap_or(30.0)
                    .min(WAIT_MOST_S);
                Op::Wait {
                    terminal: terminal()?,
                    quiet,
                    timeout,
                    pattern,
                }
            }
            "close" => Op::Close {
                terminal: terminal()?,
            },
            other => return Err(format!("no op {other:?}")),
        };
        let bot = match msg.bot {
            Some(BotArg::Info(info)) => Some(info),
            _ => None,
        };
        Ok(Self { op, bot })
    }
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~") {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            super::pty::home().join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(path),
    }
}

/// A terminal as a Bot's tools read it. Rows are absolute: 0 is the first the terminal ever had, so a row stays the
/// same row as the screen scrolls.
pub trait Screen {
    fn id(&self) -> &str;
    fn title(&self) -> String;
    fn cwd(&self) -> String;
    fn command(&self) -> Vec<String>;
    fn size(&self) -> (i64, i64);
    /// Its program's wait status once it has ended.
    fn status(&self) -> Option<i32>;
    /// The host it runs on, for a hosted one.
    fn host(&self) -> Option<String> {
        None
    }
    /// (the first row still kept, the screen's first, the row after the last).
    fn rows(&self) -> (i64, i64, i64);
    /// Rows start to end (not including it) as text, a line each, trailing spaces gone.
    fn lines(&self, start: i64, end: i64) -> Vec<String>;
    /// (column, absolute row) of the cursor.
    fn cursor(&self) -> (i64, i64);
    /// When it last drew something.
    fn changed(&self) -> Instant;
    /// When its program could first be typed to.
    fn ready(&self) -> Option<Instant>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInfo {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub command: Vec<String>,
    pub app: String,
    pub columns: i64,
    pub rows: i64,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_status: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matching_lines: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorPos {
    pub row: i64,
    pub column: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenInfo {
    pub screen: String,
    pub cursor: CursorPos,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines_above_screen: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_above: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListReply {
    pub terminals: Vec<TerminalInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadReply {
    #[serde(flatten)]
    pub info: TerminalInfo,
    #[serde(flatten)]
    pub screen: ScreenInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseReply {
    pub closed: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingReply {
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub info: Option<TerminalInfo>,
    #[serde(flatten)]
    pub screen: ScreenInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_for_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exited: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_out_after_s: Option<f64>,
}

pub fn info(term: &dyn Screen, app: &str) -> TerminalInfo {
    let (columns, rows) = term.size();
    let status = term.status();
    TerminalInfo {
        id: term.id().to_owned(),
        title: term.title(),
        cwd: term.cwd(),
        command: term.command(),
        app: app.to_owned(),
        columns,
        rows,
        running: status.is_none(),
        exit_status: status,
        host: term.host(),
        matching_lines: None,
    }
}

/// What's on its screen (above: that many lines before it too), and where the cursor is on it.
pub fn screen(term: &dyn Screen, above: i64) -> ScreenInfo {
    let (first, top, end) = term.rows();
    let above = above
        .max(0)
        .min(READ_MOST - (end - top))
        .min(top - first)
        .max(0);
    let (col, row) = term.cursor();
    let mut lines = term.lines(top - above, end);
    while lines.len() as i64 > above + 1
        && lines.last().is_some_and(String::is_empty)
        && row - (top - above) < lines.len() as i64 - 1
    {
        lines.pop();
    }
    ScreenInfo {
        screen: lines.join("\n"),
        cursor: CursorPos {
            row: row - top + 1,
            column: col + 1,
        },
        lines_above_screen: (above > 0).then_some(above),
        more_above: (top > first + above).then_some(top - first - above),
    }
}

/// The lines kept that have every word of words in them (case aside), the last 20.
pub fn matching(term: &dyn Screen, words: &str) -> Vec<String> {
    let (first, _top, end) = term.rows();
    let want: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let mut found: Vec<String> = term
        .lines(first.max(end - READ_MOST), end)
        .into_iter()
        .filter(|line| {
            let low = line.to_lowercase();
            want.iter().all(|w| low.contains(w))
        })
        .collect();
    let skip = found.len().saturating_sub(20);
    found.drain(..skip);
    found
}

/// A list request's entry for term, or None if query leaves it out.
pub fn listed(term: &dyn Screen, app: &str, query: &str) -> Option<TerminalInfo> {
    let mut out = info(term, app);
    if query.is_empty() {
        return Some(out);
    }
    let about = format!(
        "{} {} {}",
        term.title(),
        term.cwd(),
        term.command().join(" ")
    )
    .to_lowercase();
    let lines = matching(term, query);
    if lines.is_empty()
        && !query
            .to_lowercase()
            .split_whitespace()
            .all(|w| about.contains(w))
    {
        return None;
    }
    if !lines.is_empty() {
        out.matching_lines = Some(lines);
    }
    Some(out)
}

/// The row a line typed now (text, then Enter) has its answer from: the one after its echo. None for several lines.
pub fn answer_row(term: &dyn Screen, text: &str) -> Option<i64> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.strip_suffix('\n').unwrap_or(&text);
    if text.contains('\n') {
        return None;
    }
    let (col, row) = term.cursor();
    let columns = term.size().0.max(1);
    Some(row + (col + text.chars().count() as i64) / columns + 1)
}

/// Its text from row on, a line each.
pub fn written_since(term: &dyn Screen, row: i64) -> String {
    let (first, _top, end) = term.rows();
    term.lines(first.max(row).max(end - READ_MOST), end)
        .join("\n")
}

/// The text a Bot's type sends: newlines as Enter.
pub fn typed_bytes(text: &str, enter: bool) -> Vec<u8> {
    let mut out = text.replace("\r\n", "\r").replace('\n', "\r");
    if enter {
        out.push('\r');
    }
    out.into_bytes()
}

/// What a request is waiting for, checked on the frontend's timer (every 50–100 ms) till it answers.
pub enum Pending {
    /// Answer once the output has been quiet SETTLE, or SETTLE_MOST on. start: an open's (waits for its program).
    Settle {
        began: Instant,
        start: bool,
        with_info: bool,
        app: String,
    },
    Wait {
        began: Instant,
        pattern: Option<Regex>,
        quiet: Duration,
        timeout: Duration,
        seen: String,
        already: bool,
        since: Option<i64>,
    },
}

impl Pending {
    pub fn settle(start: bool, with_info: bool, app: &str) -> Self {
        Self::Settle {
            began: Instant::now(),
            start,
            with_info,
            app: app.to_string(),
        }
    }

    /// A wait on term (pattern a regex the request was checked for); since: the row the line a Bot ran last answers
    /// from, past its echo.
    pub fn wait(
        term: &dyn Screen,
        pattern: Option<&str>,
        quiet: f64,
        timeout: f64,
        since: Option<i64>,
    ) -> Self {
        let pattern = pattern.and_then(|p| Regex::new(p).ok());
        let seen = screen(term, 0).screen;
        let already = pattern.as_ref().is_some_and(|p| p.is_match(&seen));
        Self::Wait {
            began: Instant::now(),
            pattern,
            quiet: Duration::from_secs_f64(quiet.max(0.0)),
            timeout: Duration::from_secs_f64(timeout.max(0.0)),
            seen,
            already,
            since,
        }
    }

    /// The answer, once there is one.
    pub fn check(&self, term: &dyn Screen) -> Option<PendingReply> {
        let now = Instant::now();
        match self {
            Self::Settle {
                began,
                start,
                with_info,
                app,
            } => {
                let changed = term.changed().max(*began);
                let quiet = now.duration_since(changed) >= SETTLE
                    && (!start
                        || term.ready().is_some_and(|ready| {
                            term.changed() > (*began).max(ready)
                                || !screen(term, 0).screen.trim().is_empty()
                        }));
                if quiet || now.duration_since(*began) > SETTLE_MOST || term.status().is_some() {
                    return Some(PendingReply {
                        info: with_info.then(|| info(term, app)),
                        screen: screen(term, 0),
                        matched: None,
                        quiet_for_s: None,
                        exited: None,
                        timed_out_after_s: None,
                    });
                }
                None
            }
            Self::Wait {
                began,
                pattern,
                quiet,
                timeout,
                seen,
                already,
                since,
            } => {
                let got = screen(term, 0);
                let shown = got.screen.as_str();
                let mut reply = PendingReply {
                    info: None,
                    screen: got.clone(),
                    matched: None,
                    quiet_for_s: None,
                    exited: None,
                    timed_out_after_s: None,
                };
                let mut done = false;
                if let Some(p) = pattern {
                    if let Some(row) = since {
                        if let Some(m) = p.find(&written_since(term, *row)) {
                            reply.matched = Some(m.as_str().to_owned());
                            done = true;
                        }
                    } else if let Some(m) = p.find(shown)
                        && (!already || shown != seen)
                    {
                        reply.matched = Some(m.as_str().to_owned());
                        done = true;
                    }
                }
                if !done
                    && !quiet.is_zero()
                    && now.duration_since(term.changed().max(*began)) >= *quiet
                {
                    reply.quiet_for_s = Some(quiet.as_secs_f64());
                    done = true;
                }
                if !done
                    && let Some(status) = term.status()
                {
                    reply.exited = Some(status);
                    done = true;
                }
                if !done && now.duration_since(*began) >= *timeout {
                    reply.timed_out_after_s = Some(timeout.as_secs_f64());
                    done = true;
                }
                done.then_some(reply)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        lines: Vec<String>,
        cursor: (i64, i64),
    }

    impl Screen for Fake {
        fn id(&self) -> &str {
            "1.1"
        }
        fn title(&self) -> String {
            "fish".into()
        }
        fn cwd(&self) -> String {
            "/tmp".into()
        }
        fn command(&self) -> Vec<String> {
            vec!["fish".into()]
        }
        fn size(&self) -> (i64, i64) {
            (80, 4)
        }
        fn status(&self) -> Option<i32> {
            None
        }
        fn rows(&self) -> (i64, i64, i64) {
            let end = self.lines.len() as i64;
            (0, (end - 4).max(0), end)
        }
        fn lines(&self, start: i64, end: i64) -> Vec<String> {
            self.lines[start as usize..end as usize].to_vec()
        }
        fn cursor(&self) -> (i64, i64) {
            self.cursor
        }
        fn changed(&self) -> Instant {
            Instant::now() - Duration::from_secs(10)
        }
        fn ready(&self) -> Option<Instant> {
            Some(Instant::now() - Duration::from_secs(10))
        }
    }

    #[test]
    fn the_screen_without_the_rows_under_the_last_written() {
        let fake = Fake {
            lines: ["old", "$ ls", "a b", "$", "", ""]
                .map(String::from)
                .to_vec(),
            cursor: (2, 3),
        };
        let got = screen(&fake, 0);
        assert_eq!(got.screen, "a b\n$");
        assert_eq!(got.cursor, CursorPos { row: 2, column: 3 });
        assert_eq!(got.more_above, Some(2));
        let got = screen(&fake, 1);
        assert_eq!(got.screen, "$ ls\na b\n$");
        assert_eq!(matching(&fake, "LS $"), vec!["$ ls".to_string()]);
    }

    #[test]
    fn requests_are_checked() {
        assert!(Request::parse_str(r#"{"op": "type", "terminal": "1.1"}"#).is_err());
        assert!(Request::parse_str(r#"{"op": "wait", "terminal": "1.1", "pattern": "("}"#).is_err());
        assert!(Request::parse_str(r#"{"op": "nope"}"#).is_err());
        let key = Request::parse_str(r#"{"op": "key", "terminal": "1.1", "keys": "ctrl+c Enter"}"#)
            .unwrap();
        assert_eq!(
            key.op,
            Op::Key {
                terminal: "1.1".into(),
                bytes: "\x03\r".into()
            }
        );
        let wait =
            Request::parse_str(r#"{"op": "wait", "terminal": "1.1", "timeout": 999}"#).unwrap();
        assert_eq!(
            wait.op,
            Op::Wait {
                terminal: "1.1".into(),
                pattern: None,
                quiet: 2.0,
                timeout: 120.0
            }
        );
    }

    #[test]
    fn a_wait_answers_on_its_pattern() {
        let fake = Fake {
            lines: ["$ make", "done", "$"].map(String::from).to_vec(),
            cursor: (2, 2),
        };
        let pending = Pending::wait(&fake, Some("do.e"), 0.0, 30.0, Some(1));
        assert_eq!(pending.check(&fake).unwrap().matched.as_deref(), Some("done"));
    }
}
