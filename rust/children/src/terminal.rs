//! A terminal's program as its terminal's closed: hung up on (SIGHUP), as a terminal that goes does.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};

/// When it's told again, still there: a shell can lose it, one that's just handing over to its last command (zsh
/// hears it itself, then becomes a program that never did). Not at once: some take a second one as "now" (vim).
const AGAIN: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];

/// The program a terminal was opened for, which leads a process group of its own.
#[derive(Clone)]
pub struct Program(Arc<State>);

struct State {
    pid: libc::pid_t,
    /// Waited for: its number may be another's now.
    collected: AtomicBool,
    told: AtomicBool,
}

impl Program {
    pub fn new(pid: i32) -> Self {
        Self(Arc::new(State { pid, collected: false.into(), told: false.into() }))
    }

    pub fn pid(&self) -> i32 {
        self.0.pid
    }

    /// To be said as soon as it's been waited for.
    pub fn collected(&self) {
        self.0.collected.store(true, SeqCst);
    }

    /// It and all in its group told that their terminal's gone; it alone again if it's still there (not what it may
    /// have started to save its work as it heard).
    pub fn hang_up(&self) {
        self.tell(true);
        if self.0.told.swap(true, SeqCst) {
            return;
        }
        let program = self.clone();
        let _ = std::thread::Builder::new().name("terminal-close".into()).stack_size(64 * 1024).spawn(move || {
            for wait in AGAIN {
                std::thread::sleep(wait);
                program.tell(false);
            }
        });
    }

    fn tell(&self, group: bool) {
        let pid = self.0.pid;
        if pid <= 0 || self.0.collected.load(SeqCst) {
            return;
        }
        // SAFETY: a child of this process's that's not been waited for: its number is its own.
        unsafe {
            if !group || libc::killpg(pid, libc::SIGHUP) != 0 {
                libc::kill(pid, libc::SIGHUP);
            }
        }
    }
}
