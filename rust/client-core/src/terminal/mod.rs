//! Multiplex's terminals, without a toolkit: the keys a Bot types ([`keys`]), clears done as iTerm2 does them
//! (baude-clears), a terminal's program here or on a host ([`pty`]) and the socket a Bot's terminal tools reach this
//! process's terminals through ([`link`]). GPUI draws them (alacritty_terminal).

#[cfg(not(target_arch = "wasm32"))]
pub mod hosted;
pub mod keys;
pub mod link;
pub mod pty;

/// Whether a title is only what a Windows console calls a program that hasn't given one: its file, "Administrator: "
/// before it (in Windows' language) where it's run as one.
pub fn untitled(title: &str) -> bool {
    let file = title.split_once(": ").map_or(title, |(_, file)| file);
    let drive = file.as_bytes().get(..3).is_some_and(|d| d[0].is_ascii_alphabetic() && &d[1..] == b":\\");
    drive && file.to_ascii_lowercase().ends_with(".exe")
}

#[cfg(test)]
#[test]
fn a_consoles_name_for_a_program_is_no_title() {
    assert!(untitled(r"C:\Program Files\PowerShell\7\pwsh.exe"));
    assert!(untitled(r"Administrator: C:\Windows\System32\cmd.EXE"));
    for title in ["", "zsh", "~/work: make", r"C:\work", r"Administrator: C:\Windows\System32\cmd.exe - ping -t example.com"] {
        assert!(!untitled(title), "{title}");
    }
}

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
/// hostname's first part: what a terminal here says it runs on.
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
    #[cfg(windows)]
    let alive = |pid: i64| u32::try_from(pid).is_ok_and(baude_pipe::pid_alive);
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
