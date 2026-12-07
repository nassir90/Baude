//! The one MLX server on this machine (pi-claude --serve: mlx_vlm.server behind its gate), as what uses it joins and
//! leaves it, as baudelib/mlxserver.py does: each user a file in run/users/ named for its process (<pid>-<its mark>
//! here), the server's keeper stopping it once the last has gone.

use std::{
    fs,
    os::fd::AsRawFd,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::models;

const START_S: u64 = 300;

fn run_dir() -> PathBuf {
    models::pi_dir().join("run")
}

/// The server's OpenAI-compatible API, through its gate.
pub(crate) fn base_url() -> String {
    format!("http://127.0.0.1:{}/v1", models::mlx_port())
}

pub(crate) fn log_path() -> PathBuf {
    models::pi_dir().join("logs/server.log")
}

pub(crate) fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    let there = unsafe { libc::kill(pid, 0) } == 0;
    there || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// server.json: who keeps the server, on which port (the Python keeper's file too).
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    pid: i32,
    #[serde(default)]
    port: Option<u16>,
}

/// The process keeping the server (pi-claude --serve), as server.json says.
pub(crate) fn keeper() -> Option<i32> {
    serde_json::from_slice::<Kept>(&fs::read(run_dir().join("server.json")).ok()?)
        .ok()
        .map(|k| k.pid)
}

/// server.json removed, if `pid` is still the keeper it names (under the run lock).
pub(crate) fn forget_keeper(pid: i32) {
    if keeper() == Some(pid) {
        let _ = fs::remove_file(run_dir().join("server.json"));
    }
}

/// The run lock (run/lock, flock'd), held while the guard lives: what join, the keeper and users() agree under.
pub(crate) struct RunLock(fs::File);

pub(crate) fn run_lock() -> std::io::Result<RunLock> {
    fs::create_dir_all(run_dir().join("users"))?;
    let lock = fs::File::create(run_dir().join("lock"))?;
    // SAFETY: an exclusive lock on a file this holds, let go of as it's closed.
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) };
    Ok(RunLock(lock))
}

impl RunLock {
    /// How many use the server: users/ files of live processes (the dead ones' cleared).
    pub(crate) fn users(&self) -> usize {
        let _ = &self.0;
        let Ok(dir) = fs::read_dir(run_dir().join("users")) else {
            return 0;
        };
        let mut n = 0;
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let pid = name.split('-').next().unwrap_or("");
            if pid.parse::<i32>().is_ok_and(pid_alive) {
                n += 1;
            } else {
                let _ = fs::remove_file(e.path());
            }
        }
        n
    }
}

/// A user's file: <pid>, or <pid>-<its mark> for one of several in a process.
fn user_file(user: Option<&str>) -> PathBuf {
    let pid = std::process::id();
    run_dir().join("users").join(match user {
        Some(u) => format!("{pid}-{u}"),
        None => pid.to_string(),
    })
}

pub(crate) fn tilde(p: &std::path::Path) -> String {
    let home = crate::state::home();
    match p.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// A user counted in (user: its mark within this process; None for the process itself), the server started if it
/// isn't running (said told so), and waited for till it answers. Err says why it can't be (or once cancelled()
/// says whoever it's for has gone).
pub(crate) fn join(
    user: Option<&str>,
    said: impl Fn(&str),
    cancelled: impl Fn() -> bool,
) -> Result<(), String> {
    if models::mlx_server().is_none() {
        return Err("mlx_vlm.server isn't installed (uv tool install mlx-vlm)".into());
    }
    let pid = {
        let _lock = run_lock().map_err(|e| crate::state::os_text(&e, None))?;
        fs::write(user_file(user), b"").map_err(|e| crate::state::os_text(&e, None))?;
        match keeper().filter(|p| pid_alive(*p)) {
            Some(p) => p,
            None => {
                let exe = models::pi_exe();
                let child = Command::new(exe)
                    .arg("--serve")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn()
                    .map_err(|e| crate::state::os_text(&e, None))?;
                let pid = child.id() as i32;
                std::thread::spawn(move || {
                    let mut child = child;
                    let _ = child.wait();
                });
                let _ = fs::write(
                    run_dir().join("server.json"),
                    serde_json::to_vec(&Kept {
                        pid,
                        port: Some(models::mlx_port()),
                    })
                    .unwrap(),
                );
                said("starting the MLX server…");
                pid
            }
        }
    };
    let agent = crate::providers::agent(Duration::from_secs(2), &base_url());
    let t0 = Instant::now();
    while t0.elapsed().as_secs() < START_S {
        if agent
            .get(format!("{}/models", base_url()))
            .call()
            .is_ok_and(|r| r.status().as_u16() < 400)
        {
            return Ok(());
        }
        if cancelled() {
            return Err("the request was cancelled while the MLX server started".into());
        }
        if !pid_alive(pid) {
            return Err(format!(
                "the MLX server stopped (see {})",
                tilde(&log_path())
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!(
        "the MLX server didn't come up in {} minutes (see {})",
        START_S / 60,
        tilde(&log_path())
    ))
}

pub(crate) fn leave(user: Option<&str>) {
    let _ = fs::remove_file(user_file(user));
}
