//! Multiplex's terminals, without a toolkit: the keys a Bot types ([`keys`]), clears done as iTerm2 does them
//! ([`clears`]), a terminal's program here or on a host ([`pty`]) and the socket a Bot's terminal tools reach this
//! process's terminals through ([`link`]). Both frontends draw them (VTE in gtk-rs, alacritty_terminal in GPUI).

pub mod clears;
#[cfg(not(target_arch = "wasm32"))]
pub mod hosted;
pub mod keys;
pub mod link;
pub mod pty;

#[derive(serde::Deserialize)]
struct MeshEndpoints {
    #[serde(default)]
    pid: Option<i64>,
    #[serde(default)]
    me: Option<MeshMe>,
}

#[derive(serde::Deserialize)]
struct MeshMe {
    #[serde(default)]
    name: Option<String>,
}

/// This machine's name as the mesh's members know it (its host process's, mesh-endpoints.json's), else its
/// hostname's first part (mesh.this_name): what a terminal here says it runs on.
pub fn this_name() -> String {
    let kept = crate::connection::runtime_dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join("mesh-endpoints.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<MeshEndpoints>(&bytes).ok());
    #[cfg(unix)]
    let alive = |pid: i64| {
        rustix::process::Pid::from_raw(pid as i32)
            .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
    };
    #[cfg(not(unix))]
    let alive = |_pid: i64| true;
    if let Some(kept) = kept
        && kept.pid.is_some_and(alive)
        && let Some(name) = kept.me.and_then(|me| me.name)
    {
        return name;
    }
    hostname().split('.').next().unwrap_or("").to_string()
}

fn hostname() -> String {
    #[cfg(unix)]
    {
        rustix::system::uname()
            .nodename()
            .to_string_lossy()
            .into_owned()
    }
    #[cfg(not(unix))]
    {
        std::env::var("COMPUTERNAME").unwrap_or_default()
    }
}
