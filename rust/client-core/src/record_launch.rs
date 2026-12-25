//! ☰ → Open in Record: the Record running here handed the chat (it shows it on
//! its Read tab and comes to the front), else Record started (its binary beside this app's, else its command in
//! ~/.local/bin), what it says kept in record.log beside the host's log; one that's
//! gone within RECORD_DIED_S is said, with where to read why.

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{copy::say, folders, prefs};

pub const RECORD_DIED_S: u64 = 8;

/// How long a start waits for the Record running to take what it's for: it says so before it's no longer watched.
pub const ANSWERS_WITHIN: Duration = Duration::from_secs(RECORD_DIED_S - 4);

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

    /// Its request to the Record running here.
    fn request_line(&self) -> String {
        #[derive(Serialize)]
        struct HandOver<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            chat: Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            host: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            notebook: Option<&'a str>,
        }
        let body = match *self {
            Open::Nothing => HandOver {
                chat: None,
                host: None,
                notebook: None,
            },
            Open::Chat(path) => HandOver {
                chat: Some(
                    std::fs::canonicalize(path)
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| path.to_owned()),
                ),
                host: None,
                notebook: None,
            },
            Open::Notebook { host, notebook } => HandOver {
                chat: None,
                host: Some(host),
                notebook: Some(notebook),
            },
        };
        serde_json::to_string(&body).unwrap_or_else(|_| "{}".into())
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

/// Resolve an explicit id before considering a notebook with the same display name.
pub fn notebook_id(name: &str, local: &[crate::record::store::Notebook], hosted: &[crate::record::store::Notebook]) -> Option<String> {
    let books = local.iter().chain(hosted);
    let folded = name.to_lowercase();
    books.clone().find(|n| n.id == name)
        .or_else(|| books.into_iter().find(|n| n.full_name().to_lowercase() == folded))
        .map(|n| n.id.clone())
}

#[test]
fn notebook_requests_keep_host_and_prefer_ids() {
    use crate::record::store::Notebook;
    let target = Open::Notebook { host: "remote", notebook: "bot:123" };
    assert_eq!(target.args(), ["--host", "remote", "--notebook", "bot:123"]);
    let received: crate::record::listen::Open = serde_json::from_str(&target.request_line()).unwrap();
    assert_eq!(received.host.as_deref(), Some("remote"));
    let local = Notebook::new("bot:123");
    let mut bot = Notebook::new("Trip");
    bot.id = "bot:123".into();
    let hosted = [bot];
    assert_eq!(notebook_id(&received.notebook.unwrap(), &[local], &hosted), Some("bot:123".into()));
    assert_eq!(notebook_id("TRIP", &[], &hosted), Some("bot:123".into()));
    assert_eq!(notebook_id("missing", &[], &hosted), None);
}

/// Whether a Record is running here.
pub fn running() -> bool {
    baude_pipe::answers(&crate::record::listen::socket_path())
}

/// The request handed to the Record running here: its pid (0 if it didn't say) if it took it, None if none runs (or it
/// doesn't answer).
pub fn hand_over(what: Open) -> Option<u32> {
    let request = format!("{}\n", what.request_line());
    let said = baude_pipe::ask_line(&crate::record::listen::socket_path(), request.as_bytes(), Duration::from_secs(2)).ok()?;
    let said = String::from_utf8_lossy(&said);
    let mut words = said.split_whitespace();
    (words.next() == Some("ok")).then(|| words.next().and_then(|p| p.parse().ok()).unwrap_or(0))
}

/// How a start of Record goes on.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    /// It's the one Record here, its place held.
    Here,
    /// The one running took what it was started for.
    Handed,
    /// There's another, and it didn't answer in this long.
    NoAnswer,
}

/// This start's place among the Records here: the one, or what it's for handed to the one there is (waited for, up to
/// within: it may only be starting).
pub fn place_or_hand_over(what: Open, within: Duration) -> Start {
    let end = Instant::now() + within;
    loop {
        if hand_over(what).is_some() {
            return Start::Handed;
        }
        match crate::record::listen::take_place() {
            Ok(true) => return Start::Here,
            Ok(false) if Instant::now() >= end => return Start::NoAnswer,
            Ok(false) => std::thread::sleep(Duration::from_millis(100)),
            // (its folder can't be written to: Record says so as it saves)
            Err(e) => {
                eprintln!("record: record.lock: {e}");
                return Start::Here;
            }
        }
    }
}

/// Where a Record started from here writes what it says.
pub fn log_path() -> PathBuf {
    folders::data().join("baude/server/record.log")
}

/// Record opened on what: the one running here handed it (None), else one started on it (its app's command where
/// that's this checkout's), or what's said if it couldn't be.
pub fn open(what: Open) -> Result<Option<Child>, String> {
    if let Some(why) = crate::links::kept_in() {
        return Err(why.into());
    }
    if hand_over(what).is_some() {
        return Ok(None);
    }
    start(what).map(Some)
}

/// Record's program: BAUDE_RECORD_BIN, else the suite's (app_list::companion: beside this app's, the site's installed
/// package, its command in ~/.local/bin if what that runs is there, the PATH); or what to say, with where it looked.
pub fn program() -> Result<PathBuf, String> {
    if let Some(given) = std::env::var_os("BAUDE_RECORD_BIN").map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(given);
    }
    match crate::app_list::companion_looked("record") {
        (Some(found), _) => Ok(found),
        (None, looked) => Err(say("window.record_missing", &[("looked", crate::app_list::looked_said(&looked).into())])),
    }
}

/// Where a Record started from here starts: this checkout, if there's one here, else home (never a folder that isn't
/// there: a site package's build names the CI machine's checkout, and starting in it failed as "No such file").
fn start_dir() -> PathBuf {
    start_dir_in(prefs::checkout_dir())
}

fn start_dir_in(checkout: Option<PathBuf>) -> PathBuf {
    checkout.filter(|c| c.is_dir()).unwrap_or_else(folders::home)
}

/// Record started on what (program()'s).
pub fn start(what: Open) -> Result<Child, String> {
    let exe = program()?;
    let mut cmd = Command::new(&exe);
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
    cmd.current_dir(start_dir())
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| {
            say(
                "window.record_not_started",
                &[("why", format!("{e} ({})", exe.display()).into())],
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
                    .replace(&folders::home().display().to_string(), "~")
                    .into(),
            )],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A site package's build names the CI machine's checkout (/Users/runner/work/Baude/Baude): Record's started in
    /// home, not there (which failed as "No such file or directory" though Record was right beside Baude).
    #[test]
    fn record_starts_in_a_folder_thats_there() {
        assert_eq!(start_dir_in(Some(PathBuf::from("/Users/runner/work/Baude/Baude/nowhere"))), folders::home());
        assert_eq!(start_dir_in(None), folders::home());
        let here = std::env::temp_dir();
        assert_eq!(start_dir_in(Some(here.clone())), here);
        assert!(start_dir().is_dir() || folders::home().as_os_str().is_empty());
    }
}
