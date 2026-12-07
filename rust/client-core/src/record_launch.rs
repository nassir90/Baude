//! ☰ → Open in Record (widgets.open_record, notes.hand_over): the Record running here handed the chat (it shows it on
//! its Read tab and comes to the front), else Record started as its app is (its command in ~/.local/bin where it's
//! this checkout's, else record.py on python3), what it says kept in record.log beside the host's log; one that's
//! gone within RECORD_DIED_S is said, with where to read why.

use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

use serde_json::json;

use crate::{copy::say, prefs};

pub const RECORD_DIED_S: u64 = 8;

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"))
}

/// Record's own data folder (notes.data_dir): RECORD_DATA, else the platform's.
fn record_data() -> PathBuf {
    if let Some(d) = std::env::var_os("RECORD_DATA") {
        return d.into();
    }
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Record")
    } else {
        data_home().join("record")
    }
}

/// The request handed to the Record running here: its pid (0 if it didn't say) if it took it, None if none runs.
#[cfg(unix)]
pub fn hand_over(chat: Option<&str>) -> Option<u32> {
    let mut stream =
        std::os::unix::net::UnixStream::connect(record_data().join("record.sock")).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let request = match chat {
        Some(path) => {
            json!({"chat": std::fs::canonicalize(path).map(|p| p.display().to_string()).unwrap_or_else(|_| path.to_owned())})
        }
        None => json!({}),
    };
    stream.write_all(format!("{request}\n").as_bytes()).ok()?;
    let mut buf = [0u8; 64];
    let n = stream.read(&mut buf).ok()?;
    let said = String::from_utf8_lossy(&buf[..n]);
    let mut words = said.split_whitespace();
    (words.next() == Some("ok")).then(|| words.next().and_then(|p| p.parse().ok()).unwrap_or(0))
}

#[cfg(not(unix))]
pub fn hand_over(_chat: Option<&str>) -> Option<u32> {
    None
}

/// Where a Record started from here writes what it says.
pub fn log_path() -> PathBuf {
    data_home().join("baude/server/record.log")
}

/// Record started with the chat (its app's command where that's this checkout's, else record.py).
pub fn start(chat: Option<&str>) -> Result<Child, String> {
    let root = prefs::checkout();
    let bins = std::env::var_os("BAUDE_BINS")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/bin"));
    let command = bins.join("record");
    let ours = std::fs::read_to_string(&command).is_ok_and(|t| {
        t.contains(&format!("root={}", root.display()))
            || t.contains(&format!("root='{}'", root.display()))
    });
    let mut cmd = if ours {
        Command::new(command)
    } else {
        let mut c = Command::new("python3");
        c.arg(root.join("record.py"));
        c
    };
    if let Some(chat) = chat {
        cmd.args(["--chat", chat]);
    }
    let log = log_path();
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    cmd.current_dir(&root)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| {
            say(
                "window.record_not_started",
                &[("why", e.to_string().into())],
            )
        })
}

/// What to say of a Record that's gone by RECORD_DIED_S, if it went wrong.
pub fn died(child: &mut Child) -> Option<String> {
    let status = child.try_wait().ok().flatten()?;
    (!status.success()).then(|| {
        say(
            "window.record_died",
            &[(
                "log",
                log_path()
                    .display()
                    .to_string()
                    .replace(&home().display().to_string(), "~")
                    .into(),
            )],
        )
    })
}
