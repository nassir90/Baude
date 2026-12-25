//! The programs Baude starts, collected as they end: on Unix one that's ended stays in the process table till whoever
//! started it waits for it, and a Baude that's up for weeks fills the number of processes a user may have
//! (BaudeInternal#774).

use std::process::Child;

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
const CHECKED_WITHIN: std::time::Duration = std::time::Duration::from_secs(600);

/// A program file that's about to take this one's place, or be tried for a limited time, checked by the system now, as
/// it'd be when it's first started (BaudeInternal#792). macOS looks through each program file it hasn't started before
/// (a second or so for ours), one after another with every other new one on the machine, and only then lets it run:
/// after a restart onto it, that's all time with no app. Comes back once it's done: on another thread than a window's.
/// Nothing of the program runs. The check stays with the file when it's renamed; a copy of it is another file.
/// Whether it was checked; elsewhere there's nothing to do.
pub fn checked(program: &std::path::Path) -> bool {
    #[cfg(target_os = "macos")]
    return first_start::checked(program, CHECKED_WITHIN);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (program, CHECKED_WITHIN);
        true
    }
}

#[cfg(target_os = "macos")]
mod first_start {
    use std::{
        io,
        os::unix::process::CommandExt,
        path::Path,
        process::{Command, Stdio},
        sync::mpsc,
        time::Duration,
    };

    /// Started traced: the system stops it before its first instruction, its check done, and it's ended there.
    pub fn checked(program: &Path, within: Duration) -> bool {
        let mut held = Command::new(program);
        held.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // SAFETY: one system call between fork and exec. Refused, it isn't started at all.
        unsafe {
            held.pre_exec(|| match libc::ptrace(libc::PT_TRACE_ME, 0, std::ptr::null_mut(), 0) {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        let Ok(child) = held.spawn() else { return false };
        let pid = child.id() as libc::pid_t;
        let (done, stopped) = mpsc::channel();
        // (followed to its end however long that takes, given up on or not: one left stopped stays till this app ends.
        // Not through Child, which takes its stopping for its end)
        let followed = std::thread::Builder::new().name("child-check".into()).stack_size(64 * 1024).spawn(move || {
            while let Some(status) = super::unix::waited(pid, 0) {
                if libc::WIFSTOPPED(status) {
                    let _ = done.send(());
                }
            }
        });
        followed.is_ok() && stopped.recv_timeout(within).is_ok()
    }
}

#[cfg(unix)]
mod unix {
    /// waitpid: a child's status as it ends (or stops, one that's traced: ended there, as checked's is), None with
    /// none to wait for, or none that's ended yet if flags say not to wait.
    pub fn waited(pid: libc::pid_t, flags: libc::c_int) -> Option<libc::c_int> {
        loop {
            let mut status = 0;
            // SAFETY: waitpid with a status of its own to write; ptrace of the child it just said is stopped.
            unsafe {
                match libc::waitpid(pid, &mut status, flags) {
                    0 => return None,
                    -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
                    -1 => return None,
                    _child => {
                        #[cfg(target_os = "macos")]
                        if libc::WIFSTOPPED(status) {
                            libc::ptrace(libc::PT_KILL, _child, std::ptr::null_mut(), 0);
                        }
                        return Some(status);
                    }
                }
            }
        }
    }

    pub fn inherited() {
        // (those that have ended: every child is an inherited one yet)
        while waited(-1, libc::WNOHANG).is_some() {}
        for pid in children() {
            // (a thread each: some go on for as long as this does)
            let _ = std::thread::Builder::new().name("child-wait".into()).stack_size(64 * 1024).spawn(move || {
                // (its pid stays its own till it's been waited for)
                while waited(pid, 0).is_some() {}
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
        assert!(super::checked(&program));
        let gone = || super::unix::children().is_empty();
        for _ in 0..100 {
            if gone() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(), "it's still there");
        assert!(!ran.exists(), "it ran");
        // (given up on, it's ended all the same)
        super::first_start::checked(&program, Duration::ZERO);
        std::thread::sleep(Duration::from_millis(500));
        assert!(gone() && !ran.exists());
        assert!(!super::checked(&dir.join("none")));
        // (and started as itself, it runs)
        assert!(std::process::Command::new(&program).status().unwrap().success() && ran.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
