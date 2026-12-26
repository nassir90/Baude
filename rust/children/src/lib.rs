//! The programs Baude starts, collected as they end: on Unix one that's ended stays in the process table till whoever
//! started it waits for it, and a Baude that's up for weeks fills the number of processes a user may have
//! (BaudeInternal#774).

use std::process::Child;

pub mod shell;
#[cfg(unix)]
pub mod terminal;

/// A program left to run on its own (a browser, an editor): collected when it ends.
pub fn leave(mut child: Child) {
    let _ = std::thread::Builder::new().name("child-wait".into()).stack_size(64 * 1024).spawn(move || child.wait());
}

/// A program run for as long as this is kept: killed once it's let go of, and collected without holding up whoever
/// let go (one can take a while to be gone).
pub struct Kept(Option<Child>);

impl Kept {
    pub fn new(child: Child) -> Self {
        Self(Some(child))
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            leave(child);
        }
    }
}

/// What the Baude this one replaced (exec: restarts in place keep the process, so its children too) had started, and
/// knows nothing of now: collected as each ends. For the start of a program that restarts so, before it starts any of
/// its own.
pub fn inherited() {
    #[cfg(unix)]
    unix::inherited();
}

/// How long a program file's check is waited for at most: on a Mac with builds going on, 5 minutes have been seen.
#[cfg(target_os = "macos")]
const CHECKED_WITHIN: std::time::Duration = std::time::Duration::from_secs(600);

/// A program file that's about to take this one's place, or be tried for a limited time, checked by the system now, as
/// it'd be when it's first started (BaudeInternal#792). macOS looks through each program file it hasn't started before
/// (a second or so for ours), one after another with every other new one on the machine, and only then lets it run:
/// after a restart onto it, that's all time with no app. Comes back once it's done: on another thread than a window's.
/// Nothing of the program runs. The check stays with the file when it's renamed; a copy of it is another file.
/// Whether it's done: false if it took too long, or going said to stop; an error if the program can't be started.
/// Elsewhere there's nothing to do.
pub fn checked_while(program: &std::path::Path, going: impl Fn() -> bool) -> std::io::Result<bool> {
    #[cfg(target_os = "macos")]
    return first_start::checked(program, CHECKED_WITHIN, going);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (program, going);
        Ok(true)
    }
}

/// checked_while, however it went: what's restarted onto next only starts slower without.
pub fn checked(program: &std::path::Path) {
    let _ = checked_while(program, || true);
}

#[cfg(target_os = "macos")]
mod first_start {
    use std::{
        io,
        os::unix::process::CommandExt,
        path::Path,
        process::{Command, Stdio},
        sync::mpsc::{self, RecvTimeoutError},
        time::{Duration, Instant},
    };

    /// Started traced, by a process of its own in between (nothing of this one is changed, and it sees to it whatever
    /// becomes of this one).
    pub fn checked(program: &Path, within: Duration, going: impl Fn() -> bool) -> io::Result<bool> {
        let mut held = Command::new(program);
        held.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // SAFETY: only system calls, between fork and exec.
        unsafe {
            held.pre_exec(|| match libc::fork() {
                -1 => Err(io::Error::last_os_error()),
                0 if libc::ptrace(libc::PT_TRACE_ME, 0, std::ptr::null_mut(), 0) == -1 => Err(io::Error::last_os_error()),
                0 => Ok(()),
                program => end_at_its_start(program),
            });
        }
        let started = Instant::now();
        let mut held = held.spawn()?;
        let (done, ended) = mpsc::channel();
        // (waited for to its end however long that takes, given up on or not)
        std::thread::Builder::new().name("child-check".into()).stack_size(64 * 1024).spawn(move || {
            let _ = done.send(held.wait().is_ok_and(|status| status.success()));
        })?;
        loop {
            match ended.recv_timeout(Duration::from_millis(200).min(within)) {
                Ok(stopped) => return Ok(stopped),
                Err(RecvTimeoutError::Timeout) if started.elapsed() < within && going() => {}
                Err(_) => return Ok(false),
            }
        }
    }

    /// The process in between: the system stops the program before its first instruction, its check done, and it's ended
    /// there. This one ends with it, 0 if it got that far.
    ///
    /// # Safety
    /// In a process just forked: system calls only.
    unsafe fn end_at_its_start(program: libc::pid_t) -> ! {
        unsafe {
            // (no socket or lock of the app's kept past its own end)
            for fd in 3..libc::getdtablesize() {
                libc::close(fd);
            }
            let mut stopped = false;
            loop {
                let mut status = 0;
                match libc::waitpid(program, &mut status, 0) {
                    -1 if *libc::__error() == libc::EINTR => {}
                    -1 => libc::_exit(1),
                    _ if libc::WIFSTOPPED(status) => {
                        stopped = true;
                        // (SIGKILL doesn't end one stopped so)
                        libc::ptrace(libc::PT_KILL, program, std::ptr::null_mut(), 0);
                    }
                    _ => libc::_exit(i32::from(!stopped)),
                }
            }
        }
    }
}

#[cfg(unix)]
mod unix {
    pub fn inherited() {
        // (those that have ended: every child is an inherited one yet)
        // SAFETY: waitpid with nowhere to put the status.
        let more = loop {
            match unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } {
                0 => break true,
                1.. => {}
                _ => break false,
            }
        };
        if !more {
            return;
        }
        for pid in children() {
            // (a thread each: some go on for as long as this does)
            let _ = std::thread::Builder::new().name("child-wait".into()).stack_size(64 * 1024).spawn(move || {
                // SAFETY: as above; one pid's, which stays its own till it's been waited for.
                while unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) } == -1
                    && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                {}
            });
        }
    }

    /// This process's children now.
    #[cfg(target_vendor = "apple")]
    pub fn children() -> Vec<libc::pid_t> {
        let mut pids = vec![0 as libc::pid_t; 4096];
        let room = std::mem::size_of_val(pids.as_slice()) as libc::c_int;
        // SAFETY: a buffer of the size said.
        let n = unsafe { libc::proc_listchildpids(libc::getpid(), pids.as_mut_ptr().cast(), room) };
        pids.truncate(n.max(0) as usize);
        pids.retain(|pid| *pid > 0);
        pids
    }

    /// This process's children now.
    #[cfg(not(target_vendor = "apple"))]
    pub fn children() -> Vec<libc::pid_t> {
        let me = std::process::id().to_string();
        let of = |stat: String| -> Option<String> {
            // (pid (name) state ppid …: a name may have anything in it, a bracket too)
            stat.rsplit_once(')')?.1.split_whitespace().nth(1).map(str::to_owned)
        };
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<libc::pid_t>().ok())
            .filter(|pid| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(of).as_deref() == Some(&*me))
            .collect()
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::{os::unix::fs::PermissionsExt, time::Duration};

    #[test]
    fn a_program_checked_runs_nothing_and_leaves_no_process() {
        let dir = std::env::temp_dir().join(format!("baude-children-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (program, ran) = (dir.join("program"), dir.join("ran"));
        std::fs::write(&program, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(super::checked_while(&program, || true).unwrap());
        let gone = || super::unix::children().is_empty();
        assert!(gone(), "it's still there");
        assert!(!ran.exists(), "it ran");
        // (given up on, it's ended all the same)
        let _ = super::first_start::checked(&program, Duration::ZERO, || true).unwrap();
        for _ in 0..100 {
            if gone() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone() && !ran.exists());
        // (one that can't be started says so)
        assert!(super::checked_while(&dir.join("none"), || true).is_err());
        // (and started as itself, it runs)
        assert!(std::process::Command::new(&program).status().unwrap().success() && ran.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
