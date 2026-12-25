//! Terminals the host runs (the wire's terminal op): a program in a pty here (portable-pty),
//! its bytes carried to whoever's attached (a connection each), what they type carried back. One is kept running a
//! while (TERMINAL_KEEP_S) once no one's attached, so a page that's been away attaches to it again (the last
//! TERMINAL_KEPT_BYTES of what it wrote shown first, its program's questions to the terminal left out).
//!
//! Their state is their own, under a lock of its own that's held only for a moment: what a program writes and what's
//! typed to it never wait for the host's (BaudeInternal#618).

use std::{
    collections::BTreeMap,
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_clears::{Clears, HOLD};
use baude_wire::{constants, types as wire};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::{mpsc, watch};

use crate::{
    outbox::Answerer,
    server::{Host, Req, Server},
    state::{expand, home},
};

const KEEP: Duration = Duration::from_secs(constants::TERMINAL_KEEP_S as u64);
const KEPT: usize = constants::TERMINAL_KEPT_BYTES as usize;
/// How long a program has to end once its console's closed.
#[cfg(not(unix))]
const ENDS_WITHIN: Duration = Duration::from_secs(5);
const REAP_EVERY: Duration = Duration::from_secs(60);

/// A connection attached to a terminal: the req of its terminal request, which its answers carry, and where they go.
#[derive(Clone)]
struct Viewer {
    req: Req,
    to: Answerer,
}

struct Terminal {
    id: String,
    argv: Vec<String>,
    cwd: String,
    title: String,
    columns: i64,
    rows: i64,
    kept: Vec<u8>,
    /// Each connection attached.
    viewers: BTreeMap<u64, Viewer>,
    status: Option<i32>,
    left: Instant,
    pid: i32,
    /// None once it's closed (Windows: as its program ends, or to end it), and for one that couldn't start.
    master: Option<Box<dyn MasterPty + Send>>,
    /// What's typed, carried to the program asynchronously (never under a lock).
    input: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// Notifies the clear-screen filter when the terminal is resized.
    resized: Option<watch::Sender<(usize, usize)>>,
    _child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    /// Its program ended by force, one that a closed console doesn't end (a window of its own).
    #[cfg(not(unix))]
    killer: Option<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
}

impl Terminal {
    fn info(&self) -> wire::TerminalInfo {
        wire::TerminalInfo {
            id: self.id.clone(),
            title: Some(self.title.clone()),
            argv: Some(self.argv.clone()),
            cwd: Some(self.cwd.clone()),
            columns: Some(self.columns.into()),
            rows: Some(self.rows.into()),
            viewers: Some((self.viewers.len() as i64).into()),
            running: Some(self.status.is_none()),
        }
    }

    fn resize(&mut self, columns: i64, rows: i64) {
        self.columns = columns;
        self.rows = rows;
        if self.status.is_none() {
            if let Some(master) = &self.master {
                let _ = master.resize(size(columns, rows));
            }
            if let Some(tx) = &self.resized {
                let _ = tx.send((rows.max(1) as usize, columns.max(1) as usize));
            }
        }
    }

    fn hang_up(&mut self) {
        if self.status.is_none() {
            #[cfg(unix)]
            {
                let group = unsafe { libc::getpgid(self.pid) };
                if group < 0 || unsafe { libc::killpg(group, libc::SIGHUP) } != 0 {
                    unsafe { libc::kill(self.pid, libc::SIGHUP) };
                }
            }
            // (no process group to hang up there: every program in a console ends as it's closed, which may wait for them)
            #[cfg(not(unix))]
            if let (Some(master), Some(mut killer)) = (self.master.take(), self.killer.take()) {
                std::thread::spawn(move || {
                    drop(master);
                    std::thread::sleep(ENDS_WITHIN);
                    let _ = killer.kill();
                });
            }
        }
    }
}

fn size(columns: i64, rows: i64) -> PtySize {
    PtySize {
        rows: rows.clamp(1, u16::MAX.into()) as u16,
        cols: columns.clamp(1, u16::MAX.into()) as u16,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// The terminals here, with state of their own apart from the host's.
#[derive(Default)]
pub(crate) struct Terminals(Mutex<Open>);

impl Terminals {
    fn open(&self) -> MutexGuard<'_, Open> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The terminals, in the order they were made, and which one each connection has.
#[derive(Default)]
struct Open {
    terms: Vec<Terminal>,
    by_conn: BTreeMap<u64, String>,
    reaped: Option<Instant>,
    /// Those whose program's being started, by the connection asking: a restart waits for them too.
    starting: BTreeMap<u64, wire::RestartBlocker>,
}

impl Open {
    fn get(&mut self, tid: &str) -> Option<&mut Terminal> {
        self.terms.iter_mut().find(|t| t.id == tid)
    }

    fn forget(&mut self, tid: &str) {
        self.terms.retain(|t| t.id != tid);
    }
}

/// What a program asks the terminal it's in (device attributes, version, cursor's place, a mode, its colours, a
/// capability): in what's replayed to one attaching, left out, so it isn't answered again into what's typed.
fn unasked(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if let Some(n) = query_at(&data[i..]) {
            i += n;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

/// The length of the terminal query data starts with (QUERIES' patterns, in order), if it starts with one.
fn query_at(d: &[u8]) -> Option<usize> {
    if d.len() < 2 || d[0] != 0x1b {
        return None;
    }
    let digits = |from: usize, semi: bool| {
        let mut j = from;
        while j < d.len() && (d[j].is_ascii_digit() || semi && d[j] == b';') {
            j += 1;
        }
        j
    };
    if d[1] == b'[' {
        // DA1, DA2, DA3: ESC [ [>=?]? [0-9;]* c
        let mut j = 2;
        if j < d.len() && b">=?".contains(&d[j]) {
            j += 1;
        }
        let k = digits(j, true);
        if k < d.len() && d[k] == b'c' {
            return Some(k + 1);
        }
        // XTVERSION: ESC [ > [0-9]* q
        if d.get(2) == Some(&b'>') {
            let k = digits(3, false);
            if k < d.len() && d[k] == b'q' {
                return Some(k + 1);
            }
        }
        // DSR, cursor position: ESC [ ?? [56] n
        let j = if d.get(2) == Some(&b'?') { 3 } else { 2 };
        if j + 1 < d.len() && (d[j] == b'5' || d[j] == b'6') && d[j + 1] == b'n' {
            return Some(j + 2);
        }
        // DECRQM: ESC [ ?? [0-9;]* $ p
        let k = digits(j, true);
        if k + 1 < d.len() && d[k] == b'$' && d[k + 1] == b'p' {
            return Some(k + 2);
        }
        // window size reports: ESC [ 1 [0-9] t
        if d.len() >= 5 && d[2] == b'1' && d[3].is_ascii_digit() && d[4] == b't' {
            return Some(5);
        }
        return None;
    }
    let ends = |from: usize| -> Option<usize> {
        if d.get(from) == Some(&0x07) {
            Some(from + 1)
        } else if d.get(from) == Some(&0x1b) && d.get(from + 1) == Some(&b'\\') {
            Some(from + 2)
        } else {
            None
        }
    };
    if d[1] == b']' {
        // OSC colour queries: ESC ] [0-9]+ ; ? (BEL | ST)
        let k = digits(2, false);
        if k > 2 && d.get(k) == Some(&b';') && d.get(k + 1) == Some(&b'?') {
            return ends(k + 2);
        }
        return None;
    }
    if d[1] == b'P' {
        if d.get(2) == Some(&b'+') && d.get(3) == Some(&b'q') {
            // XTGETTCAP: ESC P + q [0-9A-Fa-f;]* (BEL | ST)
            let mut k = 4;
            while k < d.len() && (d[k].is_ascii_hexdigit() || d[k] == b';') {
                k += 1;
            }
            return ends(k);
        }
        if d.get(2) == Some(&b'$') && d.get(3) == Some(&b'q') {
            // DECRQSS: ESC P $ q [^ESC BEL]* (BEL | ST)
            let mut k = 4;
            while k < d.len() && d[k] != 0x1b && d[k] != 0x07 {
                k += 1;
            }
            return ends(k);
        }
    }
    None
}

fn which(name: &str) -> Option<PathBuf> {
    which::which(name).ok()
}

/// A terminal request of one of this machine's own apps (whom every access rule lets), taken without the host's lock.
/// Whether it was one.
pub(crate) fn own(host: &Host, to: &Answerer, conn: u64, msg: &serde_json::Value) -> bool {
    if !msg["op"].as_str().is_some_and(|op| op.starts_with("terminal")) {
        return false;
    }
    let Ok(request) = baude_wire::Request::decode(msg) else { return false };
    // (the host going: dispatch takes nothing more)
    if !takes(&request) || host.fixed.stopped.is_set() {
        return false;
    }
    if let Some(bad) = take(&host.fixed.terminals, &host.fixed.stopped, to, conn, &request) {
        let _ = to.send(crate::server::failed(Some(request.req().cloned()), bad));
    }
    true
}

/// Is a request one of the terminals'?
pub(crate) fn takes(request: &baude_wire::Request) -> bool {
    use baude_wire::Request;
    matches!(
        request,
        Request::Terminal(_)
            | Request::TerminalIn(_)
            | Request::TerminalResize(_)
            | Request::TerminalClose(_)
            | Request::Terminals(_)
    )
}

/// A terminal request on conn (terminal, terminal_in, terminal_resize, terminal_close, terminals), answered to to:
/// None, or the error said.
pub(crate) fn take(
    terminals: &Arc<Terminals>,
    stopped: &crate::flag::Flag,
    to: &Answerer,
    conn: u64,
    request: &baude_wire::Request,
) -> Option<String> {
    use baude_wire::Request;
    let nonzero = |n: &Option<baude_wire::Integer>| n.as_ref().and_then(baude_wire::Integer::as_i64).filter(|n| *n != 0);
    let asked = match request {
        Request::Terminals(t) => {
            let listed = terminals.open().terms.iter().map(Terminal::info).collect();
            let _ = to.send(wire::TerminalsReply { req: t.req.clone(), terminals: Some(listed), ..Default::default() });
            return None;
        }
        Request::Terminal(t) => t,
        Request::TerminalIn(_) | Request::TerminalResize(_) | Request::TerminalClose(_) => {
            return on_mine(&mut terminals.open(), conn, request);
        }
        _ => return None,
    };
    let viewer = Viewer { req: asked.req.clone(), to: to.clone() };
    let mut open = terminals.open();
    if open.by_conn.contains_key(&conn) {
        return Some("This connection already has a terminal open: one at a time".to_owned());
    }
    if let Some(tid) = asked.attach.clone().filter(|t| !t.is_empty()) {
        let Some(term) = open.get(&tid) else {
            return Some(format!("no terminal {tid} here (terminals: the ones there are)"));
        };
        if let (Some(c), Some(r)) = (nonzero(&asked.columns), nonzero(&asked.rows)) {
            term.resize(c, r);
        }
        attach(&mut open, conn, &tid, viewer);
        return None;
    }
    let argv = match &asked.argv {
        Some(a) if a.is_empty() => return Some("argv is a list of strings".to_owned()),
        argv => argv.clone(),
    };
    let text = |t: &Option<String>| t.clone().filter(|t| !t.is_empty());
    // (a program's started with no lock held: a restart is told of it first, and one that's begun starts nothing)
    let what = argv.as_ref().map(|a| a.join(" "));
    let name = text(&asked.title).or_else(|| what.clone()).unwrap_or_default();
    let starting = wire::RestartBlocker { kind: wire::RestartBlockerKind::Terminal, name, what, ..Default::default() };
    open.starting.insert(conn, starting);
    drop(open);
    if stopped.is_set() {
        terminals.open().starting.remove(&conn);
        return None;
    }
    let made = started(argv, text(&asked.cwd), text(&asked.title), nonzero(&asked.columns), nonzero(&asked.rows));
    let mut open = terminals.open();
    open.starting.remove(&conn);
    match made {
        Ok((term, pump)) => {
            let tid = term.id.clone();
            open.terms.push(term);
            attach(&mut open, conn, &tid, viewer);
            drop(open);
            if let Some(pump) = pump {
                tokio::spawn(pump.run(terminals.clone(), tid));
            }
        }
        Err(e) => return Some(e),
    }
    None
}

/// terminal_in, terminal_resize, terminal_close: to the terminal conn has.
fn on_mine(open: &mut Open, conn: u64, request: &baude_wire::Request) -> Option<String> {
    use baude_wire::Request;
    let op = request.op();
    let mine = open.by_conn.get(&conn).cloned();
    let Some(term) = mine.and_then(|tid| open.get(&tid)) else {
        return Some(format!("{op}: this connection has no terminal"));
    };
    match request {
        Request::TerminalIn(typed) => {
            let Ok(data) = crate::text::b64_decode(typed.data.as_deref().unwrap_or_default()) else {
                return Some("terminal_in's data is base64".to_owned());
            };
            if term.status.is_none()
                && let Some(input) = &term.input
            {
                let _ = input.send(data);
            }
        }
        Request::TerminalResize(r) => {
            let (Some(c), Some(rows)) = (r.columns.as_i64(), r.rows.as_i64()) else {
                return Some("columns and rows are whole numbers".to_owned());
            };
            term.resize(c, rows);
        }
        Request::TerminalClose(_) => {
            term.hang_up();
            detach(open, conn);
        }
        _ => {}
    }
    None
}

/// A program started in a pty of its own: its terminal, and what carries what it writes (none if it couldn't start).
fn started(
    argv: Option<Vec<String>>,
    cwd: Option<String>,
    title: Option<String>,
    columns: Option<i64>,
    rows: Option<i64>,
) -> Result<(Terminal, Option<Pump>), String> {
    let mut argv = argv.unwrap_or_else(baude_children::shell::login);
    if matches!(argv[0].as_str(), "kubectl" | "helm") {
        let tool = env::var(format!("BAUDE_{}", argv[0].to_uppercase()))
            .ok()
            .filter(|t| !t.is_empty())
            .or_else(|| which(&argv[0]).map(|p| p.display().to_string()))
            .unwrap_or_else(|| argv[0].clone());
        argv[0] = tool;
    }
    let cwd = cwd
        .filter(|c| expand(c).is_dir())
        .unwrap_or_else(|| home().display().to_string());
    let title = title.unwrap_or_else(|| {
        Path::new(&argv[0])
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    });
    let columns = columns.unwrap_or(80);
    let rows = rows.unwrap_or(24);
    let pair = native_pty_system()
        .openpty(size(columns, rows))
        .map_err(|e| e.to_string())?;
    // (one that can't be run: its child says why and ends with 127)
    let missing = match which(&argv[0]) {
        // (Windows has no such child: starting it says so below)
        None if cfg!(windows) => None,
        Some(_) => None,
        None if argv[0].contains('/') && Path::new(&argv[0]).exists() => Some("Permission denied"),
        None => Some("No such file or directory"),
    };
    let run: Vec<String> = match missing {
        Some(why) => vec![
            "/bin/sh".into(),
            "-c".into(),
            "printf '%s\\r\\n' \"$0\"; exit 127".into(),
            format!("{}: {why}", argv[0]),
        ],
        None => argv.clone(),
    };
    let mut command = CommandBuilder::new(&run[0]);
    command.args(&run[1..]);
    command.cwd(expand(&cwd));
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "Multiplex");
    #[cfg(windows)]
    baude_children::shell::hear_ctrl_c();
    let child = match pair.slave.spawn_command(command) {
        Ok(child) => child,
        Err(e) => {
            // (it says it can't run it, and ends: 127)
            let said = format!(
                "{}: {}\r\n",
                argv[0],
                e.to_string().rsplit(": ").next().unwrap_or_default()
            );
            drop(pair);
            return Ok((couldnt_start(argv, cwd, title, columns, rows, said), None));
        }
    };
    drop(pair.slave);
    let pid = child.process_id().unwrap_or(0) as i32;
    #[cfg(not(unix))]
    let killer = Some(child.clone_killer());
    // (Unix keeps the child and waits on its pid; Windows hands the child to the pump to wait on)
    #[cfg(unix)]
    let (kept_child, waited) = (Some(child), None);
    #[cfg(not(unix))]
    let (kept_child, waited) = (None, Some(child));
    let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let (input, mut typed) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::task::spawn_blocking(move || {
        while let Some(data) = typed.blocking_recv() {
            if writer
                .write_all(&data)
                .and_then(|()| writer.flush())
                .is_err()
            {
                return;
            }
        }
    });
    let (resized_tx, resized_rx) = watch::channel((rows.max(1) as usize, columns.max(1) as usize));
    let tid = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
    let term = Terminal {
        id: tid,
        argv,
        cwd,
        title,
        columns,
        rows,
        kept: Vec::new(),
        viewers: BTreeMap::new(),
        status: None,
        left: Instant::now(),
        pid,
        master: Some(pair.master),
        input: Some(input),
        resized: Some(resized_tx),
        _child: kept_child,
        #[cfg(not(unix))]
        killer,
    };
    let pump = Pump {
        reader,
        resized: resized_rx,
        rows: rows.max(1) as usize,
        columns: columns.max(1) as usize,
        pid,
        waited,
    };
    Ok((term, Some(pump)))
}

/// A program that couldn't start: a terminal that says so and has ended (127).
fn couldnt_start(
    argv: Vec<String>,
    cwd: String,
    title: String,
    columns: i64,
    rows: i64,
    said: String,
) -> Terminal {
    let tid = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
    Terminal {
        id: tid,
        argv,
        cwd,
        title,
        columns,
        rows,
        kept: said.into_bytes(),
        viewers: BTreeMap::new(),
        status: Some(127),
        left: Instant::now(),
        pid: 0,
        master: None,
        input: None,
        resized: None,
        _child: None,
        #[cfg(not(unix))]
        killer: None,
    }
}

/// What a terminal's program wrote, kept and sent its viewers. Whether the terminal's there.
fn deliver(terminals: &Terminals, tid: &str, data: &[u8]) -> bool {
    if data.is_empty() {
        return true;
    }
    let viewers: Vec<Viewer> = {
        let mut open = terminals.open();
        let Some(term) = open.get(tid) else {
            return false;
        };
        term.kept.extend_from_slice(data);
        if term.kept.len() > KEPT {
            let over = term.kept.len() - KEPT;
            term.kept.drain(..over);
        }
        term.viewers.values().cloned().collect()
    };
    if !viewers.is_empty() {
        let said = STANDARD.encode(data);
        for Viewer { req, to } in viewers {
            let _ = to.send(wire::TerminalOut { req, data: Some(said.clone()), ..Default::default() });
        }
    }
    true
}

/// What carries a terminal's program's writing to its viewers.
struct Pump {
    reader: Box<dyn Read + Send>,
    resized: watch::Receiver<(usize, usize)>,
    rows: usize,
    columns: usize,
    pid: i32,
    /// (Windows: the child itself, waited on as it ends; Unix waits on pid)
    waited: Option<Box<dyn portable_pty::Child + Send + Sync>>,
}

impl Pump {
    /// What a terminal's program writes, its clears rewritten cleanly and carried to its viewers till it ends;
    /// then its status, and its end said.
    async fn run(self, terminals: Arc<Terminals>, tid: String) {
        let Self { mut reader, mut resized, rows, columns, pid, waited } = self;
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(32);
        tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; 65536];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.blocking_send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        // (Windows: what's read ends only once the console's closed, not with the program in it)
        #[cfg(not(unix))]
        let waited = waited.map(|mut child| {
            let (terminals, tid) = (terminals.clone(), tid.clone());
            tokio::task::spawn_blocking(move || {
                let status = child.wait();
                let console = terminals.open().get(&tid).and_then(|term| term.master.take());
                drop(console);
                status
            })
        });
        let mut clears = Clears::new(rows, columns);
        let mut sizing = true;
        loop {
            if clears.has_held() {
                tokio::select! {
                    chunk = rx.recv() => match chunk {
                        Some(data) => {
                            let out = clears.take(&data, true);
                            if !deliver(&terminals, &tid, &out) {
                                break;
                            }
                        }
                        None => {
                            let out = clears.flush();
                            deliver(&terminals, &tid, &out);
                            break;
                        }
                    },
                    res = resized.changed(), if sizing => {
                        // (the terminal gone, its sender with it: not waited on again, or this would spin)
                        if res.is_ok() {
                            let (r, c) = *resized.borrow();
                            clears.size(r, c);
                        } else {
                            sizing = false;
                        }
                    }
                    () = tokio::time::sleep(HOLD) => {
                        let out = clears.flush();
                        if !deliver(&terminals, &tid, &out) {
                            break;
                        }
                    }
                }
            } else {
                tokio::select! {
                    chunk = rx.recv() => match chunk {
                        Some(data) => {
                            let out = clears.take(&data, true);
                            if !deliver(&terminals, &tid, &out) {
                                break;
                            }
                        }
                        None => break,
                    },
                    res = resized.changed(), if sizing => {
                        // (the terminal gone, its sender with it: not waited on again, or this would spin)
                        if res.is_ok() {
                            let (r, c) = *resized.borrow();
                            clears.size(r, c);
                        } else {
                            sizing = false;
                        }
                    }
                }
            }
        }
        #[cfg(not(unix))]
        let code = {
            let _ = pid;
            match waited {
                Some(waited) => waited.await.ok().and_then(Result::ok).map_or(-1, |status| status.exit_code() as i32),
                None => -1,
            }
        };
        #[cfg(unix)]
        let code = tokio::task::spawn_blocking(move || {
            let _ = waited;
            let mut status = 0;
            if pid > 0 && unsafe { libc::waitpid(pid, &mut status, 0) } == pid {
                if libc::WIFEXITED(status) {
                    libc::WEXITSTATUS(status)
                } else if libc::WIFSIGNALED(status) {
                    -libc::WTERMSIG(status)
                } else {
                    -1
                }
            } else {
                -1
            }
        })
        .await
        .unwrap_or(-1);
        let mut open = terminals.open();
        let Some(term) = open.get(&tid) else {
            return;
        };
        term.status = Some(code);
        for viewer in term.viewers.values() {
            let _ = viewer.to.send(ended(viewer.req.clone(), code));
        }
        if term.viewers.is_empty() {
            open.forget(&tid);
        }
    }
}

fn ended(req: Req, status: i32) -> wire::TerminalEnd {
    wire::TerminalEnd { req, status: Some(Some(i64::from(status).into())), ..Default::default() }
}

fn attach(open: &mut Open, conn: u64, tid: &str, viewer: Viewer) {
    let Some(term) = open.get(tid) else {
        return;
    };
    let Viewer { req, to } = viewer.clone();
    term.viewers.insert(conn, viewer);
    let _ = to.send(wire::TerminalOpened {
        req: req.clone(),
        id: Some(term.id.clone()),
        title: Some(term.title.clone()),
        argv: Some(term.argv.clone()),
        cwd: Some(term.cwd.clone()),
        ..Default::default()
    });
    let kept = unasked(&term.kept);
    if !kept.is_empty() {
        let _ = to.send(wire::TerminalOut { req: req.clone(), data: Some(STANDARD.encode(&kept)), ..Default::default() });
    }
    if let Some(status) = term.status {
        let _ = to.send(ended(req, status));
    }
    open.by_conn.insert(conn, tid.to_owned());
}

fn detach(open: &mut Open, conn: u64) {
    let Some(tid) = open.by_conn.remove(&conn) else {
        return;
    };
    let Some(term) = open.get(&tid) else {
        return;
    };
    term.viewers.remove(&conn);
    if term.viewers.is_empty() {
        term.left = Instant::now();
    }
    if term.status.is_some() && term.viewers.is_empty() {
        open.forget(&tid);
    }
}

/// conn's gone: its terminal left running, for KEEP, to be attached to again.
pub(crate) fn gone(terminals: &Terminals, conn: u64) {
    detach(&mut terminals.open(), conn);
}

/// Each minute: a terminal no one's been attached to for KEEP hung up.
pub(crate) fn reap(terminals: &Terminals) {
    let terms = &mut *terminals.open();
    if terms.reaped.is_some_and(|r| r.elapsed() < REAP_EVERY) {
        return;
    }
    if terms.reaped.is_none() {
        terms.reaped = Some(Instant::now());
        return;
    }
    terms.reaped = Some(Instant::now());
    let idle: Vec<String> = terms
        .terms
        .iter()
        .filter(|t| t.viewers.is_empty() && t.left.elapsed() > KEEP)
        .map(|t| t.id.clone())
        .collect();
    for tid in idle {
        if let Some(t) = terms.get(&tid) {
            t.hang_up();
            if t.status.is_some() {
                terms.forget(&tid);
            }
        }
    }
}

/// Each terminal running that someone's attached to, as a pending restart lists it (RestartBlocker).
pub(crate) fn blocking(server: &Server) -> Vec<wire::RestartBlocker> {
    let mut out = listed(server, true);
    out.extend(server.terminals.open().starting.values().cloned());
    out
}

/// Each terminal running that no one's attached to: a restart doesn't wait for it, and ends it.
pub(crate) fn left(server: &Server) -> Vec<wire::RestartBlocker> {
    listed(server, false)
}

fn listed(server: &Server, attached: bool) -> Vec<wire::RestartBlocker> {
    server
        .terminals
        .open()
        .terms
        .iter()
        .filter(|t| t.viewers.is_empty() != attached && t.status.is_none())
        .map(|t| wire::RestartBlocker {
            kind: wire::RestartBlockerKind::Terminal,
            terminal: Some(t.id.clone()),
            name: t.title.clone(),
            what: Some(t.argv.join(" ")),
            ..Default::default()
        })
        .collect()
}

/// Is a terminal still running here?
pub(crate) fn running(server: &Server) -> bool {
    let open = server.terminals.open();
    !open.starting.is_empty() || open.terms.iter().any(|t| t.status.is_none())
}

#[cfg(test)]
mod tests {
    use super::unasked;

    #[test]
    fn a_replay_leaves_out_what_programs_asked_the_terminal() {
        // DA1, DA2, XTVERSION, DSR, DECRQM, a window size report, an OSC colour query (BEL and ST): left out
        let asked = b"a\x1b[c\x1b[>c\x1b[>0q\x1b[6n\x1b[?2026$p\x1b[18t\x1b]11;?\x07\x1b]10;?\x1b\\b";
        assert_eq!(unasked(asked), b"ab");
        // what draws stays: colours, cursor moves, a title
        let drawn = b"\x1b[31mred\x1b[0m\x1b[2;3H\x1b]0;title\x07";
        assert_eq!(unasked(drawn), drawn);
    }
}
