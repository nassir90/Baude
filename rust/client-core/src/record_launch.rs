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

/// What Record's opened on: nothing in particular, a chat's file, or a host's notebook (a Bot's docs: bot:<id>).
#[derive(Clone, Copy, Debug)]
pub enum Open<'a> {
    Nothing,
    Chat(&'a str),
    Notebook { host: &'a str, notebook: &'a str },
}

impl Open<'_> {
    /// A chat if there's one, else nothing.
    pub fn chat(chat: Option<&str>) -> Open<'_> {
        chat.map_or(Open::Nothing, Open::Chat)
    }

    /// Its request to the Record running here (notes.hand_over's).
    fn request(&self) -> serde_json::Value {
        match *self {
            Open::Nothing => json!({}),
            Open::Chat(path) => json!({"chat": std::fs::canonicalize(path)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| path.to_owned())}),
            Open::Notebook { host, notebook } => json!({"host": host, "notebook": notebook}),
        }
    }

    /// Its arguments to a Record started on it.
    fn args(&self) -> Vec<&str> {
        match *self {
            Open::Nothing => vec![],
            Open::Chat(path) => vec!["--chat", path],
            Open::Notebook { host, notebook } => vec!["--host", host, "--notebook", notebook],
        }
    }
}

/// The request handed to the Record running here: its pid (0 if it didn't say) if it took it, None if none runs.
#[cfg(unix)]
pub fn hand_over(what: Open) -> Option<u32> {
    let mut stream =
        std::os::unix::net::UnixStream::connect(crate::record::listen::socket_path()).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let request = what.request();
    stream.write_all(format!("{request}\n").as_bytes()).ok()?;
    let mut buf = [0u8; 64];
    let n = stream.read(&mut buf).ok()?;
    let said = String::from_utf8_lossy(&buf[..n]);
    let mut words = said.split_whitespace();
    (words.next() == Some("ok")).then(|| words.next().and_then(|p| p.parse().ok()).unwrap_or(0))
}

#[cfg(not(unix))]
pub fn hand_over(_what: Open) -> Option<u32> {
    None
}

/// Where a Record started from here writes what it says.
pub fn log_path() -> PathBuf {
    data_home().join("baude/server/record.log")
}

/// Record opened on what: the one running here handed it (None), else one started on it (its app's command where
/// that's this checkout's, else this checkout's record.py, found as it runs), or what's said if it couldn't be.
pub fn open(what: Open) -> Result<Option<Child>, String> {
    if hand_over(what).is_some() {
        return Ok(None);
    }
    start(what).map(Some)
}

/// Record started on what (its app's command where that's this checkout's, else record.py).
pub fn start(what: Open) -> Result<Child, String> {
    let root = prefs::checkout();
    let bins = std::env::var_os("BAUDE_BINS")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/bin"));
    let command = bins.join("record");
    let ours = std::fs::read_to_string(&command).is_ok_and(|t| {
        t.contains(&format!("root={}", root.display()))
            || t.contains(&format!("root='{}'", root.display()))
    });
    // (the Rust Record beside this app (a release's, a build's), else ~/.local/bin's if it's this checkout's, else
    // record.py while the checkout has it)
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("record")))
        .filter(|p| p.is_file());
    let mut cmd = if let Some(exe) = std::env::var_os("BAUDE_RECORD_BIN")
        .map(PathBuf::from)
        .or(beside)
    {
        Command::new(exe)
    } else if ours {
        Command::new(command)
    } else {
        let mut c = Command::new("python3");
        c.arg(root.join("record.py"));
        c
    };
    cmd.args(what.args());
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
