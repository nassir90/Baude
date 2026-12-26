//! A terminal's program: run in a pty of its own here (portable-pty), what it writes passed through [`Clears`] on
//! its way to the screen, or run on a host by its host process (wire's terminal op, [`super::hosted`]). Either way
//! the frontend gets [`PtyEvent`]s and sends keys, sizes and the hang-up through [`Pty`].

use std::{
    collections::HashMap,
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread,
};

use baude_clears::{Clears, HOLD};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug)]
pub enum PtyEvent {
    /// Bytes for the screen (clears already done).
    Output(Vec<u8>),
    /// The program can be typed to (a hosted one: its host said it's open; its id there).
    Opened(Option<String>),
    /// Its program ended: the wait status as VTE reports it (exit code << 8, or the signal), and what its host said.
    Exited(i32, Option<String>),
    /// It couldn't be started, or its host was lost: said in the terminal, then it's ended.
    Failed(String),
}

/// What the frontend does to a terminal's program.
pub trait Pty: Send {
    fn write(&self, data: &[u8]);
    fn resize(&self, columns: u16, rows: u16);
    /// Its program sent SIGHUP (as a terminal closed sends it), or its host told to end it.
    fn hang_up(&self);
}

/// The environment a terminal's program starts with.
pub fn terminal_env() -> HashMap<String, String> {
    let mut env: HashMap<String, String> = std::env::vars().collect();
    #[cfg(target_os = "linux")]
    for &key in crate::startup::graphics_ours() {
        env.remove(key);
    }
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    env.insert("TERM_PROGRAM".into(), "Multiplex".into());
    env
}

pub use crate::folders::home;

pub struct LocalPty {
    /// None once it's closed (Windows: as its program ends, or to end it).
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pid: Option<u32>,
    #[cfg(unix)]
    program: Option<baude_children::terminal::Program>,
    /// Its program ended by force, one that a closed console doesn't end (a window of its own).
    #[cfg(windows)]
    killer: Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
    clears: mpsc::Sender<(u16, u16)>,
}

impl LocalPty {
    /// argv run in cwd (home if it isn't a folder) at columns × rows; its events to `events`.
    pub fn spawn(
        argv: &[String],
        cwd: &Path,
        columns: u16,
        rows: u16,
        extra_env: &HashMap<String, String>,
        events: UnboundedSender<PtyEvent>,
    ) -> Result<Self, String> {
        let size = PtySize {
            rows: rows.max(1),
            cols: columns.max(1),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(fd) = pair.master.as_raw_fd() {
            utf8_line_editing(fd);
        }
        let Some((program, args)) = argv.split_first() else {
            return Err("nothing to run".into());
        };
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.cwd(if cwd.is_dir() {
            cwd.to_path_buf()
        } else {
            home()
        });
        command.env_clear();
        for (k, v) in terminal_env().into_iter().chain(extra_env.clone()) {
            command.env(k, v);
        }
        #[cfg(windows)]
        baude_children::shell::hear_ctrl_c();
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        drop(pair.slave);
        let pid = child.process_id();
        #[cfg(unix)]
        let program = pid.and_then(|pid| i32::try_from(pid).ok()).map(baude_children::terminal::Program::new);
        #[cfg(unix)]
        let waited = program.clone();
        #[cfg(windows)]
        let killer = Mutex::new(child.clone_killer());
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let master = Arc::new(Mutex::new(Some(pair.master)));
        // (Windows: what's read ends only once the console's closed, not with the program in it)
        #[cfg(windows)]
        let ended = {
            let (master, mut child) = (Arc::clone(&master), child);
            thread::Builder::new()
                .name("terminal-end".into())
                .spawn(move || {
                    let status = child.wait();
                    close(&master);
                    status
                })
                .map_err(|e| e.to_string())?
        };
        let (raw_tx, raw_rx) = mpsc::channel::<Option<Vec<u8>>>();
        let (size_tx, size_rx) = mpsc::channel::<(u16, u16)>();
        thread::Builder::new()
            .name("terminal-read".into())
            .spawn(move || {
                let mut buf = vec![0u8; 65536];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if raw_tx.send(Some(buf[..n].to_vec())).is_err() {
                                return;
                            }
                        }
                    }
                }
                let _ = raw_tx.send(None);
            })
            .map_err(|e| e.to_string())?;
        thread::Builder::new()
            .name("terminal-clears".into())
            .spawn(move || {
                let mut clears = Clears::new(rows.into(), columns.into());
                loop {
                    while let Ok((c, r)) = size_rx.try_recv() {
                        clears.size(r.into(), c.into());
                    }
                    let got = if clears.has_held() {
                        match raw_rx.recv_timeout(HOLD) {
                            Ok(got) => got,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                let _ = events.send(PtyEvent::Output(clears.flush()));
                                continue;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => None,
                        }
                    } else {
                        raw_rx.recv().ok().flatten()
                    };
                    match got {
                        Some(data) => {
                            let out = clears.take(&data, true);
                            if !out.is_empty() && events.send(PtyEvent::Output(out)).is_err() {
                                break;
                            }
                        }
                        None => {
                            let rest = clears.flush();
                            if !rest.is_empty() {
                                let _ = events.send(PtyEvent::Output(rest));
                            }
                            break;
                        }
                    }
                }
                #[cfg(unix)]
                let status = { child }.wait().ok();
                #[cfg(unix)]
                waited.inspect(|program| program.collected());
                #[cfg(windows)]
                let status = ended.join().ok().and_then(Result::ok);
                let status = status.map_or(-1, |status| wait_status(&status));
                let _ = events.send(PtyEvent::Exited(status, None));
            })
            .map_err(|e| e.to_string())?;
        let pty = Self {
            master,
            writer: Arc::new(Mutex::new(writer)),
            pid,
            #[cfg(unix)]
            program,
            #[cfg(windows)]
            killer,
            clears: size_tx,
        };
        Ok(pty)
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
}

/// How long a program has to end once its console's closed.
#[cfg(windows)]
const ENDS_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// A terminal's console closed (once): its programs are told it's gone, and end. It may wait for them.
#[cfg(windows)]
fn close(master: &Mutex<Option<Box<dyn MasterPty + Send>>>) {
    let closed = master.lock().ok().and_then(|mut master| master.take());
    drop(closed);
}

fn wait_status(status: &portable_pty::ExitStatus) -> i32 {
    if status.signal().is_some() {
        // (killed by a signal: portable-pty names it; SIGHUP's the one a closed terminal sends)
        1
    } else {
        // (a crash on Windows is a number too large for one: 1)
        i32::try_from(status.exit_code()).ok().filter(|code| *code < 1 << 23).unwrap_or(1) << 8
    }
}

#[cfg(unix)]
fn utf8_line_editing(fd: std::os::fd::RawFd) {
    use rustix::termios::{InputModes, OptionalActions, tcgetattr, tcsetattr};
    // SAFETY: the master's descriptor is open for as long as the pair, which outlives this call.
    let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
    if let Ok(mut mode) = tcgetattr(fd) {
        mode.input_modes |= InputModes::IUTF8;
        let _ = tcsetattr(fd, OptionalActions::Now, &mode);
    }
}

impl Pty for LocalPty {
    fn write(&self, data: &[u8]) {
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(data);
            let _ = writer.flush();
        }
    }

    fn resize(&self, columns: u16, rows: u16) {
        if let Ok(master) = self.master.lock()
            && let Some(master) = &*master
        {
            let _ = master.resize(PtySize {
                rows: rows.max(1),
                cols: columns.max(1),
                pixel_width: 0,
                pixel_height: 0,
            });
        }
        let _ = self.clears.send((columns, rows));
    }

    fn hang_up(&self) {
        #[cfg(unix)]
        if let Some(program) = &self.program {
            program.hang_up();
        }
        #[cfg(windows)]
        {
            let master = Arc::clone(&self.master);
            let Ok(mut killer) = self.killer.lock().map(|killer| killer.clone_killer()) else { return };
            let _ = thread::Builder::new().name("terminal-close".into()).spawn(move || {
                close(&master);
                thread::sleep(ENDS_WITHIN);
                let _ = killer.kill();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// What a program here draws, and its status once it's ended; `at` it's hung up on, if that's drawn.
    fn ran(line: &str, at: &str) -> (String, i32) {
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let pty = LocalPty::spawn(&baude_children::shell::running(line), &home(), 80, 24, &HashMap::new(), tx).unwrap();
        // (no answer in a minute, and it's ended: the test fails on its status rather than waits on)
        let (told, waits) = mpsc::channel::<()>();
        let mut out = String::new();
        std::thread::scope(|threads| {
            let pty = &pty;
            threads.spawn(move || {
                if waits.recv_timeout(Duration::from_secs(60)).is_err_and(|e| e == mpsc::RecvTimeoutError::Timeout) {
                    pty.hang_up();
                }
            });
            let _told = told;
            let mut hung_up = false;
            loop {
                match events.blocking_recv().unwrap() {
                    PtyEvent::Output(data) => {
                        let data = String::from_utf8_lossy(&data).into_owned();
                        // (a console asks as it starts where the cursor is, and waits for it)
                        if data.contains("\x1b[6n") {
                            pty.write(b"\x1b[1;1R");
                        }
                        out += &data;
                        if !at.is_empty() && out.contains(at) && !std::mem::replace(&mut hung_up, true) {
                            pty.hang_up();
                        }
                    }
                    PtyEvent::Exited(status, _) => return (out, status),
                    other => panic!("{other:?}"),
                }
            }
        })
    }

    #[test]
    fn a_programs_last_words_come_and_then_its_status() {
        let (out, status) = ran("echo hello; exit 3", "");
        assert!(out.contains("hello"), "{out:?}");
        assert_eq!(status, 3 << 8);
    }

    #[test]
    fn a_program_hung_up_on_ends_with_what_it_started() {
        let line = if cfg!(windows) { "echo hello; ping -n 50 127.0.0.1" } else { "echo hello; sleep 50" };
        let began = std::time::Instant::now();
        let (out, status) = ran(line, "hello");
        assert!(out.contains("hello") && status != 0, "{status} {out:?}");
        assert!(began.elapsed() < Duration::from_secs(40), "{:?}", began.elapsed());
    }

    /// (what it starts as it hears, to save its work, isn't told again)
    #[cfg(unix)]
    #[test]
    fn a_program_hung_up_on_has_time_to_save() {
        let line = r#"exec /bin/sh -c 'trap "sleep 2; echo saved; exit 5" HUP; echo hello; while :; do sleep 1; done'"#;
        let (out, status) = ran(line, "hello");
        assert!(out.contains("saved") && status == 5 << 8, "{status} {out:?}");
    }

    /// (as zsh is when it's hung up on while it hands over to its last command)
    #[cfg(unix)]
    #[test]
    fn a_program_whose_shell_kept_the_hang_up_to_itself_is_told_again() {
        let line = r#"exec /bin/sh -c 'trap heard=1 HUP; echo hello; while [ -z "$heard" ]; do sleep 1; done; exec sleep 50'"#;
        let began = std::time::Instant::now();
        let (out, status) = ran(line, "hello");
        assert!(out.contains("hello") && status != 0, "{status} {out:?}");
        assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
    }
}
