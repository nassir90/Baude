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

use serde_json::json;

use crate::models;

const START_S: u64 = 300;

fn run_dir() -> PathBuf {
    models::pi_dir().join("run")
}

/// The server's OpenAI-compatible API, through its gate.
pub(crate) fn base_url() -> String {
    format!("http://127.0.0.1:{}/v1", models::mlx_port())
}

fn log_path() -> PathBuf {
    models::pi_dir().join("logs/server.log")
}

fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    let there = unsafe { libc::kill(pid, 0) } == 0;
    there || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn keeper() -> Option<i32> {
    let v: serde_json::Value =
        serde_json::from_slice(&fs::read(run_dir().join("server.json")).ok()?).ok()?;
    v["pid"].as_i64().map(|p| p as i32)
}

fn user_file(user: &str) -> PathBuf {
    run_dir()
        .join("users")
        .join(format!("{}-{user}", std::process::id()))
}

fn tilde(p: &std::path::Path) -> String {
    let home = crate::state::home();
    match p.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// A user counted in, the server started if it isn't running, and waited for till it answers. Err says why it
/// can't be (or once cancelled() says whoever it's for has gone).
pub(crate) fn join(user: &str, cancelled: impl Fn() -> bool) -> Result<(), String> {
    if models::mlx_server().is_none() {
        return Err("mlx_vlm.server isn't installed (uv tool install mlx-vlm)".into());
    }
    let pid = {
        fs::create_dir_all(run_dir().join("users")).map_err(|e| crate::state::os_text(&e, None))?;
        let lock = fs::File::create(run_dir().join("lock"))
            .map_err(|e| crate::state::os_text(&e, None))?;
        // SAFETY: an exclusive lock on a file this holds, let go of as it's closed.
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) };
        fs::write(user_file(user), b"").map_err(|e| crate::state::os_text(&e, None))?;
        match keeper().filter(|p| pid_alive(*p)) {
            Some(p) => p,
            None => {
                let exe = std::env::var_os("BAUDE_PI_CLAUDE")
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| models::repo().join("pi-claude/pi-claude"), PathBuf::from);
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
                    serde_json::to_vec(&json!({"pid": pid, "port": models::mlx_port()})).unwrap(),
                );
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

pub(crate) fn leave(user: &str) {
    let _ = fs::remove_file(user_file(user));
}
