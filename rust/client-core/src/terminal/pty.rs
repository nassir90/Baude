//! A terminal's program: run in a pty of its own here (portable-pty), what it writes passed through [`Clears`] on
//! its way to the screen, or run on a host by its host process (wire's terminal op, [`super::hosted`]). Either way
//! the frontend gets [`PtyEvent`]s and sends keys, sizes and the hang-up through [`Pty`].

use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc::UnboundedSender;

use super::clears::Clears;

/// The start of a sequence, held for the rest of it: sent as it is if no more comes this soon.
const HOLD: Duration = Duration::from_millis(50);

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

/// The environment a terminal's program starts with (multiplexterm.Terminal.spawn's).
pub fn terminal_env() -> HashMap<String, String> {
    let mut env: HashMap<String, String> = std::env::vars().collect();
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    env.insert("TERM_PROGRAM".into(), "Multiplex".into());
    env
}

/// The user's shell, as a login shell: what a terminal runs when nothing is asked for.
pub fn login_shell() -> Vec<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/sh".into());
    vec![shell, "-l".into()]
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub struct LocalPty {
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pid: Option<u32>,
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
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        drop(pair.slave);
        let pid = child.process_id();
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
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
                let mut clears = Clears::new(rows, columns);
                loop {
                    while let Ok((c, r)) = size_rx.try_recv() {
                        clears.size(r, c);
                    }
                    let got = if clears.holding() {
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
                let status = match child.wait() {
                    Ok(status) => wait_status(&status),
                    Err(_) => -1,
                };
                let _ = events.send(PtyEvent::Exited(status, None));
            })
            .map_err(|e| e.to_string())?;
        let pty = Self {
            master: Arc::new(Mutex::new(pair.master)),
            writer: Arc::new(Mutex::new(writer)),
            pid,
            clears: size_tx,
        };
        Ok(pty)
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
}

fn wait_status(status: &portable_pty::ExitStatus) -> i32 {
    if status.signal().is_some() {
        // (killed by a signal: portable-pty names it; SIGHUP's the one a closed terminal sends)
        1
    } else {
        (status.exit_code() as i32) << 8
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
        if let Ok(master) = self.master.lock() {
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
        if let Some(pid) = self
            .pid
            .and_then(|pid| rustix::process::Pid::from_raw(pid as i32))
        {
            use rustix::process::{Signal, kill_process, kill_process_group};
            if kill_process_group(pid, Signal::HUP).is_err() {
                let _ = kill_process(pid, Signal::HUP);
            }
        }
    }
}
