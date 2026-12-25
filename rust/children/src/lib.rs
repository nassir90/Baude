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
