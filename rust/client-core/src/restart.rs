//! A host's restart and what it waits for (meshui.ask_restart, restart_dialog, restart_said): ☰ → Restart Daemon,
//! ☰ → Mesh's Update, and Baude's Update with things running open "Waiting For": a row for each thing the restart
//! waits for (a chat running a command, a task's run, an agent, an attached terminal), See Thread on each, the
//! restart paused while it's open; Restart (once nothing's running), Force Restart (now). Restarting the app itself
//! (☰ → Restart Baude) puts every window back as it was, drafts too.

use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{copy::say, state::HostItem};

/// The restart asked of a host: once nothing blocks it ("free"), or "now"; "pause" while Waiting For is open.
pub fn restart_msg(now: bool) -> Value {
    json!({"op": "restart", "do": if now {"now"} else {"free"}})
}

pub fn pause_msg() -> Value {
    json!({"op": "restart", "do": "pause"})
}

/// This head's pause let go of (a restart of its own is never asked by it).
pub fn free_msg() -> Value {
    json!({"op": "restart", "do": "free"})
}

/// A host on older code, which doesn't take restart: asked as it was then.
pub fn older_msg(now: bool) -> Value {
    if now {
        json!({"op": "quit", "restart": true})
    } else {
        json!({"op": "quit", "restart": true, "if_idle": true})
    }
}

/// The wire's "unsupported operation" code: an older host's answer to restart.
pub const UNSUPPORTED: &str = "unsupported_operation";

/// What a host's pending restart's toast says (its info's restart), or None; host: its name, said first.
pub fn said(state: &Value, host: Option<&str>) -> Option<String> {
    if !state.is_object() {
        return None;
    }
    let said = if state["paused"].as_bool() == Some(true) {
        say("hosts.restart_paused", &[])
    } else {
        let n = state["blockers"].as_array().map_or(0, Vec::len);
        say("hosts.restart_waiting", &[("n", n.into())])
    };
    Some(match host {
        Some(host) => say(
            "hosts.restart_on",
            &[("host", host.into()), ("said", said.into())],
        ),
        None => said,
    })
}

/// A row of Waiting For.
#[derive(Clone, Debug, PartialEq)]
pub struct Blocker {
    pub title: String,
    pub tip: Option<String>,
    pub icon: &'static str,
    /// A task's run waiting for input: drawn in the warning colour.
    pub waiting: bool,
    /// See Thread's target: the chat (its host's key and id) or terminal.
    pub session: Option<String>,
    pub terminal: Option<String>,
    /// A Bot's (the chat's own, or the Bot its subchat works for): (host key, chat id, name), drawn as its picture.
    pub bot: Option<(String, String, String)>,
}

/// Waiting For's rows: the host's restart's blockers (its info's restart, else what an Update said), then the
/// app's own (own: what the app restarting stops besides, "running: <command>"…).
pub fn blockers(
    state: &Value,
    own: &[String],
    host_key: &str,
    chat: impl Fn(&str) -> Option<(String, Option<(String, String, String)>)>,
) -> Vec<Blocker> {
    let mut out = vec![];
    for b in state["blockers"].as_array().into_iter().flatten() {
        let session = b["session"].as_str().map(str::to_owned);
        let known = (b["kind"] == "chat")
            .then(|| session.as_deref().and_then(&chat))
            .flatten();
        let title = known
            .as_ref()
            .map(|(name, _)| name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| b["name"].as_str().map(str::to_owned))
            .or_else(|| b["what"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let mut tips: Vec<String> = vec![title.clone()];
        if let Some(what) = b["what"].as_str()
            && what != title
        {
            tips.push(what.to_owned());
        }
        let bot = session.as_deref().and_then(&chat).and_then(|(_, bot)| bot);
        let _ = host_key;
        out.push(Blocker {
            title,
            tip: Some(tips.join("\n")).filter(|t| !t.is_empty()),
            icon: if b["waiting"].as_bool() == Some(true) {
                "baude-waiting-symbolic"
            } else {
                match b["kind"].as_str() {
                    Some("task") => "media-playback-start-symbolic",
                    Some("agent") => "emblem-system-symbolic",
                    Some("terminal") => "input-keyboard-symbolic",
                    _ => "utilities-terminal-symbolic",
                }
            },
            waiting: b["waiting"].as_bool() == Some(true),
            session,
            terminal: b["terminal"].as_str().map(str::to_owned),
            bot,
        });
    }
    for what in own {
        out.push(Blocker {
            title: what.clone(),
            tip: Some(what.clone()),
            icon: "utilities-terminal-symbolic",
            waiting: false,
            session: None,
            terminal: None,
            bot: None,
        });
    }
    out
}

/// What the app keeps across ☰ → Restart Baude: each window as it was (its folder, chat, size, side panel), and
/// every chat's draft.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RestartState {
    pub windows: Vec<WindowState>,
    pub drafts: Vec<(Option<HostItem>, String)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WindowState {
    pub cwd: String,
    pub session: Option<String>,
    pub size: Option<(i32, i32)>,
    pub panel: bool,
}

fn state_path() -> Option<PathBuf> {
    let strategy = etcetera::choose_base_strategy().ok()?;
    use etcetera::BaseStrategy;
    Some(
        strategy
            .state_dir()
            .unwrap_or_else(|| strategy.data_dir())
            .join("baude/rust-restart.json"),
    )
}

/// Kept for the next process (written whole, then it's exec'd).
pub fn keep(state: &RestartState) -> std::io::Result<()> {
    let path = state_path().ok_or_else(|| std::io::Error::other("no state folder"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_vec(state)?)
}

/// What the last process kept, taken (read once, then gone).
pub fn take() -> Option<RestartState> {
    let path = state_path()?;
    let bytes = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    serde_json::from_slice(&bytes).ok()
}

/// The arguments a window is started again with.
pub fn window_args(window: &WindowState) -> Vec<String> {
    let mut args = vec!["--cwd".to_owned(), window.cwd.clone()];
    if let Some(session) = &window.session {
        args.extend(["--session".to_owned(), session.clone()]);
    }
    if let Some((w, h)) = window.size {
        args.extend(["--size".to_owned(), format!("{w}x{h}")]);
    }
    if window.panel {
        args.push("--panel".to_owned());
    }
    args
}

/// Drafts by chat, as kept.
pub fn drafts(state: &RestartState) -> BTreeMap<Option<HostItem>, String> {
    state.drafts.iter().cloned().collect()
}

/// This process replaced by a fresh one with args (Unix: exec; elsewhere a new one started and this one gone).
pub fn exec_self(args: &[String]) -> std::io::Error {
    let Ok(exe) = std::env::current_exe() else {
        return std::io::Error::other("no executable");
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        std::process::Command::new(exe).args(args).exec()
    }
    #[cfg(not(unix))]
    {
        match std::process::Command::new(exe).args(args).spawn() {
            Ok(_) => std::process::exit(0),
            Err(error) => error,
        }
    }
}

/// ☰ → Quit Baude's last step: every Emission running here asked to quit (Baude's own socket left alone).
#[cfg(unix)]
pub fn quit_emissions() {
    use sha1::{Digest, Sha1};
    use std::io::Write;
    let Ok(runtime) = crate::connection::runtime_dir() else {
        return;
    };
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
        .join("baude/emission");
    let home: String = Sha1::digest(format!("{}\0home", data.display()).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()[..20]
        .to_owned()
        + ".sock";
    let Ok(entries) = std::fs::read_dir(runtime.join("emission")) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".sock") || name == home {
            continue;
        }
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(entry.path()) {
            let _ = s.set_write_timeout(Some(std::time::Duration::from_secs(3)));
            let _ = s.write_all(b"{\"op\": \"quit\"}\n");
        }
    }
}

#[cfg(not(unix))]
pub fn quit_emissions() {}

/// Quit's ask of this machine's host: stop once idle, or now (confirmed).
pub fn quit_msg(confirmed: bool) -> Value {
    if confirmed {
        json!({"op": "quit"})
    } else {
        json!({"op": "quit", "if_idle": true})
    }
}

/// What a busy answer to quit says it would stop.
pub fn quit_blockers(reply: &Value, this_machine: &str) -> Vec<String> {
    let said: Vec<String> = reply["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            format!(
                "{this_machine}'s host process: {}",
                c["what"].as_str().unwrap_or("a command")
            )
        })
        .collect();
    if said.is_empty() {
        vec![format!("{this_machine}'s host process")]
    } else {
        said
    }
}
