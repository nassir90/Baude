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
use serde_json::{Map, Value, json};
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

/// msg to the process listening at path: its answer (Err with what went wrong, or what it said did).
#[cfg(unix)]
pub fn ask(path: &Path, msg: &Value, timeout: Duration) -> Result<Value, String> {
    let got = crate::lines::ask(path, msg, timeout).map_err(|e| match e.kind() {
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof => {
            "lost the connection to the terminal before it answered".to_string()
        }
        _ => e.to_string(),
    })?;
    if let Some(error) = got.get("error").and_then(Value::as_str) {
        return Err(error.to_string());
    }
    Ok(got)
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
            match ask(path, &json!({"op": "info"}), Duration::from_secs(3)) {
                Ok(info) => info.get("opens").and_then(Value::as_bool).unwrap_or(false),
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
    let msg = json!({"op": "open", "argv": argv, "cwd": cwd, "title": title, "show": true});
    openers()
        .iter()
        .any(|path| ask(path, &msg, Duration::from_secs(10)).is_ok())
}

/// One request from a Bot's tools, to answer once.
pub struct Call {
    pub request: Result<Request, String>,
    asked: crate::lines::Asked,
}

impl Call {
    pub fn answer(self, reply: Value) {
        self.asked.answer(reply);
    }

    pub fn fail(self, why: impl Into<String>) {
        self.answer(json!({"error": why.into()}));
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
                    let request = Request::parse(&asked.msg);
                    if calls.send(Call { request, asked }).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { _lines: lines })
    }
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
    pub bot: Option<Value>,
}

impl Request {
    pub fn parse(msg: &Map<String, Value>) -> Result<Self, String> {
        let s = |k: &str| msg.get(k).and_then(Value::as_str).map(str::to_string);
        let terminal = || {
            s("terminal")
                .ok_or_else(|| "no terminal given (list_terminals: the ones there are)".to_string())
        };
        let op = match msg.get("op").and_then(Value::as_str).unwrap_or("") {
            "info" => Op::Info,
            "list" => Op::List {
                query: s("query").unwrap_or_default().trim().to_string(),
            },
            "open" => {
                let argv = match msg.get("argv") {
                    None | Some(Value::Null) => s("command").map(|c| {
                        let shell = std::env::var("SHELL")
                            .ok()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("/bin/sh".into());
                        vec![shell, "-lc".into(), c]
                    }),
                    Some(Value::Array(items)) => Some(
                        items
                            .iter()
                            .map(|a| a.as_str().map(str::to_string))
                            .collect::<Option<Vec<_>>>()
                            .ok_or("argv is a list of strings")?,
                    ),
                    Some(_) => return Err("argv is a list of strings".into()),
                };
                let argv = argv.filter(|a| !a.is_empty());
                let cwd = s("cwd").filter(|c| !c.is_empty()).map(|c| expand_home(&c));
                if let Some(cwd) = &cwd
                    && !cwd.is_dir()
                {
                    return Err(format!("no folder {}", cwd.display()));
                }
                Op::Open {
                    argv,
                    cwd,
                    title: s("title"),
                    show: msg.get("show").and_then(Value::as_bool).unwrap_or(false),
                }
            }
            "read" => Op::Read {
                terminal: terminal()?,
                above: msg.get("lines_above").and_then(Value::as_i64).unwrap_or(0),
            },
            "type" => {
                let text = s("text").ok_or("type needs text")?;
                Op::Type {
                    terminal: terminal()?,
                    text,
                    enter: msg.get("enter").and_then(Value::as_bool).unwrap_or(false),
                }
            }
            "key" => {
                let keys = s("keys")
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
                let pattern = s("pattern").filter(|p| !p.is_empty());
                if let Some(p) = &pattern {
                    Regex::new(p).map_err(|e| format!("pattern: {e}"))?;
                }
                let number = |k: &str| msg.get(k).and_then(Value::as_f64).filter(|n| *n != 0.0);
                Op::Wait {
                    terminal: terminal()?,
                    quiet: number("quiet").unwrap_or(if pattern.is_some() { 0.0 } else { 2.0 }),
                    timeout: number("timeout").unwrap_or(30.0).min(WAIT_MOST_S),
                    pattern,
                }
            }
            "close" => Op::Close {
                terminal: terminal()?,
            },
            other => return Err(format!("no op {other:?}")),
        };
        Ok(Self {
            op,
            bot: msg.get("bot").filter(|b| b.is_object()).cloned(),
        })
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

pub fn info(term: &dyn Screen, app: &str) -> Map<String, Value> {
    let (columns, rows) = term.size();
    let mut out = Map::new();
    out.insert("id".into(), json!(term.id()));
    out.insert("title".into(), json!(term.title()));
    out.insert("cwd".into(), json!(term.cwd()));
    out.insert("command".into(), json!(term.command()));
    out.insert("app".into(), json!(app));
    out.insert("columns".into(), json!(columns));
    out.insert("rows".into(), json!(rows));
    out.insert("running".into(), json!(term.status().is_none()));
    if let Some(status) = term.status() {
        out.insert("exit_status".into(), json!(status));
    }
    if let Some(host) = term.host() {
        out.insert("host".into(), json!(host));
    }
    out
}

/// What's on its screen (above: that many lines before it too), and where the cursor is on it.
pub fn screen(term: &dyn Screen, above: i64) -> Map<String, Value> {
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
    let mut out = Map::new();
    out.insert("screen".into(), json!(lines.join("\n")));
    out.insert(
        "cursor".into(),
        json!({"row": row - top + 1, "column": col + 1}),
    );
    if above > 0 {
        out.insert("lines_above_screen".into(), json!(above));
    }
    if top > first + above {
        out.insert("more_above".into(), json!(top - first - above));
    }
    out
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
pub fn listed(term: &dyn Screen, app: &str, query: &str) -> Option<Map<String, Value>> {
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
        out.insert("matching_lines".into(), json!(lines));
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
        let seen = screen(term, 0)
            .get("screen")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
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
    pub fn check(&self, term: &dyn Screen) -> Option<Value> {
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
                                || !screen(term, 0)["screen"]
                                    .as_str()
                                    .unwrap_or("")
                                    .trim()
                                    .is_empty()
                        }));
                if quiet || now.duration_since(*began) > SETTLE_MOST || term.status().is_some() {
                    let mut out = if *with_info {
                        info(term, app)
                    } else {
                        Map::new()
                    };
                    out.extend(screen(term, 0));
                    return Some(Value::Object(out));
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
                let shown = got["screen"].as_str().unwrap_or("");
                let mut why = None;
                if let Some(p) = pattern {
                    if let Some(row) = since {
                        if let Some(m) = p.find(&written_since(term, *row)) {
                            why = Some(json!({"matched": m.as_str()}));
                        }
                    } else if let Some(m) = p.find(shown)
                        && (!already || shown != seen)
                    {
                        why = Some(json!({"matched": m.as_str()}));
                    }
                }
                if why.is_none()
                    && !quiet.is_zero()
                    && now.duration_since(term.changed().max(*began)) >= *quiet
                {
                    why = Some(json!({"quiet_for_s": quiet.as_secs_f64()}));
                }
                if why.is_none()
                    && let Some(status) = term.status()
                {
                    why = Some(json!({"exited": status}));
                }
                if why.is_none() && now.duration_since(*began) >= *timeout {
                    why = Some(json!({"timed_out_after_s": timeout.as_secs_f64()}));
                }
                let Value::Object(mut out) = why? else {
                    unreachable!()
                };
                out.extend(got);
                Some(Value::Object(out))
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
        assert_eq!(got["screen"], "a b\n$");
        assert_eq!(got["cursor"], json!({"row": 2, "column": 3}));
        assert_eq!(got["more_above"], 2);
        let got = screen(&fake, 1);
        assert_eq!(got["screen"], "$ ls\na b\n$");
        assert_eq!(matching(&fake, "LS $"), vec!["$ ls".to_string()]);
    }

    #[test]
    fn requests_are_checked() {
        let parse = |v: Value| Request::parse(v.as_object().unwrap());
        assert!(parse(json!({"op": "type", "terminal": "1.1"})).is_err());
        assert!(parse(json!({"op": "wait", "terminal": "1.1", "pattern": "("})).is_err());
        assert!(parse(json!({"op": "nope"})).is_err());
        let key = parse(json!({"op": "key", "terminal": "1.1", "keys": "ctrl+c Enter"})).unwrap();
        assert_eq!(
            key.op,
            Op::Key {
                terminal: "1.1".into(),
                bytes: "\x03\r".into()
            }
        );
        let wait = parse(json!({"op": "wait", "terminal": "1.1", "timeout": 999})).unwrap();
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
        assert_eq!(pending.check(&fake).unwrap()["matched"], "done");
    }
}
