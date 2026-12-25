//! This machine's host process running but not answering: found by the lock it holds, ended and started again.
//! Unix only: Windows lets no one read a lock file another holds.

use crate::connection::Identity;

/// The host process here, if it's there (it has held its lock a while, and isn't stopping) and doesn't answer: its pid.
#[cfg(unix)]
pub async fn pid(identity: &Identity) -> Option<u32> {
    let pid = tokio::task::spawn_blocking(|| unix::held(&unix::state())).await.ok()??;
    (!unix::answers(identity).await).then_some(pid)
}

/// The one at pid ended (asked first, killed if it's still there 10 seconds on), and another started; at once if it
/// answers after all, or is gone. Why, if none could be started.
#[cfg(unix)]
pub async fn restart(pid: u32, identity: &Identity) -> Result<(), String> {
    if self::pid(identity).await == Some(pid) {
        let _ = tokio::task::spawn_blocking(move || unix::end(pid, &unix::state())).await;
    }
    if unix::answers(identity).await {
        return Ok(());
    }
    unix::start()?;
    for _ in 0..40 {
        if unix::answers(identity).await {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    Err(unix::none_started())
}

#[cfg(not(unix))]
pub async fn pid(_identity: &Identity) -> Option<u32> {
    None
}

#[cfg(not(unix))]
pub async fn restart(_pid: u32, _identity: &Identity) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
mod unix {
    use std::{
        fs::{File, OpenOptions, TryLockError},
        os::unix::process::CommandExt,
        path::{Path, PathBuf},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    use rustix::process::{Pid, Signal, kill_process, kill_process_group};

    use crate::{
        connection::{Connection, Endpoint, Error, Identity},
        copy::say,
        folders,
    };

    /// One this new may still be starting: its lock's taken before it listens.
    const STARTING: Duration = Duration::from_secs(60);
    /// How long it's given to end when it's asked to.
    const GRACE: Duration = Duration::from_secs(10);

    pub fn state() -> PathBuf {
        folders::data().join("baude/server")
    }

    /// The lock the host process here holds while it runs, named after the machine (daemon-core's state.rs).
    fn lock_path(state: &Path) -> PathBuf {
        let name = rustix::system::uname().nodename().to_string_lossy().into_owned();
        let name: String = name
            .split('.')
            .next()
            .unwrap_or("")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c } else { '-' })
            .take(64)
            .collect();
        state.join(format!("host-{}.lock", if name.is_empty() { "host" } else { &name }))
    }

    /// Who holds the lock now.
    fn holder(state: &Path) -> Option<u32> {
        let path = lock_path(state);
        let file = File::open(&path).ok()?;
        match file.try_lock_shared() {
            Err(TryLockError::WouldBlock) => std::fs::read_to_string(&path).ok()?.trim().parse().ok().filter(|pid| *pid > 1),
            _ => None,
        }
    }

    /// The host process holding its lock for long enough to have started, and not stopping.
    pub fn held(state: &Path) -> Option<u32> {
        let pid = holder(state)?;
        let since = std::fs::metadata(lock_path(state)).ok()?.modified().ok()?.elapsed().ok()?;
        (since >= STARTING && !state.join(".stopping").exists()).then_some(pid)
    }

    /// Whether the host process here answers a hello, whatever it says to it.
    pub async fn answers(identity: &Identity) -> bool {
        !matches!(Connection::connect(&Endpoint::Local, identity).await, Err(Error::Io(_) | Error::Timeout | Error::Closed))
    }

    /// pid ended, its agents with it where it leads a group of its own.
    pub fn end(pid: u32, state: &Path) {
        let Some(target) = i32::try_from(pid).ok().and_then(Pid::from_raw) else { return };
        for (signal, wait) in [(Signal::TERM, GRACE), (Signal::KILL, Duration::from_secs(2))] {
            if holder(state) != Some(pid) {
                return;
            }
            if kill_process_group(target, signal).is_err() {
                let _ = kill_process(target, signal);
            }
            let asked = Instant::now();
            while holder(state) == Some(pid) && asked.elapsed() < wait {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    fn log() -> PathBuf {
        state().join("host.log")
    }

    pub fn none_started() -> String {
        say("host_status.none_started", &[("log", log().to_string_lossy().as_ref().into())])
    }

    /// Another started, by the command the daemon's install wrote.
    pub fn start() -> Result<(), String> {
        let bins = folders::set("BAUDE_BINS").unwrap_or_else(|| folders::home().join(".local/bin"));
        let _ = std::fs::create_dir_all(state());
        let log = OpenOptions::new().create(true).append(true).open(log()).map_err(|_| none_started())?;
        let mut command = Command::new(bins.join("baude-headless"));
        #[cfg(target_os = "linux")]
        for key in crate::startup::graphics_ours() {
            command.env_remove(key);
        }
        command
            .arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .process_group(0)
            .spawn()
            .map(baude_children::leave)
            .map_err(|_| none_started())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn holding(state: &Path, age: Duration) -> (File, std::process::Child) {
            let child = Command::new("sleep").arg("30").process_group(0).spawn().unwrap();
            let file = OpenOptions::new().create(true).truncate(true).write(true).open(lock_path(state)).unwrap();
            file.try_lock().unwrap();
            std::fs::write(lock_path(state), child.id().to_string()).unwrap();
            file.set_modified(std::time::SystemTime::now() - age).unwrap();
            (file, child)
        }

        #[test]
        fn only_a_settled_one_holding_its_lock_is_found() {
            let dir = tempfile::tempdir().unwrap();
            assert_eq!(held(dir.path()), None, "no lock");
            let (file, mut child) = holding(dir.path(), Duration::from_secs(5));
            assert_eq!(held(dir.path()), None, "still starting");
            file.set_modified(std::time::SystemTime::now() - STARTING * 2).unwrap();
            assert_eq!(held(dir.path()), Some(child.id()));
            std::fs::write(dir.path().join(".stopping"), "").unwrap();
            assert_eq!(held(dir.path()), None, "stopping");
            std::fs::remove_file(dir.path().join(".stopping")).unwrap();
            drop(file);
            // (a process another test starts can hold a copy of the file for a moment)
            for _ in 0..50 {
                if held(dir.path()).is_some() {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            assert_eq!(held(dir.path()), None, "its lock let go of");
            child.kill().unwrap();
            child.wait().unwrap();
        }

        #[test]
        fn ending_it_signals_only_the_one_that_holds_the_lock() {
            let dir = tempfile::tempdir().unwrap();
            let (file, mut child) = holding(dir.path(), STARTING * 2);
            end(child.id() + 1, dir.path());
            assert!(child.try_wait().unwrap().is_none(), "another pid's asked for: left alone");
            let (pid, state) = (child.id(), dir.path().to_owned());
            let ending = std::thread::spawn(move || end(pid, &state));
            assert!(!child.wait().unwrap().success());
            drop(file);
            ending.join().unwrap();
        }
    }
}
