//! Record's notebooks kept by one program at a time: the Record that's running, or the host with none running. By the
//! programs themselves: a host process, and a built Record (BAUDE_TEST_RECORD, its program; the parts with one are left
//! out without it: its windows are on the screen, so that's .github/workflows/windows-check.yml's).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use baude_wire::types::{NotebookChange, Notes, NotesOp, NotesReply};
use client_core::{
    connection::{Client, Connection, Endpoint, Identity},
    record::{data_dir, listen},
    record_launch::{self, Open},
};
use serde_json::{Value, json};

mod common;
use common::{Running, at_home, host};

/// Another host's change to the page, as its Record sends it: whether the Record here made it (else the host, in the
/// file).
async fn write(client: &Client, was: &str, text: &str) -> Result<bool, String> {
    let page = |text: &str| BTreeMap::from([("Home".to_owned(), text.to_owned())]);
    let change: NotebookChange = serde_json::from_value(json!({"id": "trip", "was": page(was), "pages": page(text)})).unwrap();
    let ask = Notes {
        op: NotesOp::Value,
        req: None,
        trace: None,
        action: Some("write".into()),
        have: None,
        changes: Some(vec![change]),
        moved: None,
    };
    let reply = client.call_or_error::<Notes, NotesReply>(&ask).await.unwrap().map_err(|e| e.error)?;
    if let Some(why) = reply.error {
        return Err(why);
    }
    assert_eq!(reply.done, Some(vec!["trip".to_owned()]));
    println!("{was} -> {text}: by {:?}", reply.by);
    Ok(reply.by.as_deref() == Some("record"))
}

/// The page as records.json has it.
fn page() -> String {
    let kept: Value = serde_json::from_slice(&std::fs::read(data_dir().join("records.json")).unwrap()).unwrap();
    kept["records"][0]["pages"]["Home"].as_str().unwrap().to_owned()
}

fn until<T>(what: &str, mut got: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(got) = got() {
            return got;
        }
        assert!(Instant::now() < end, "{what}: not in a minute");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The process of the Record running here, as it says it.
fn here() -> Option<u32> {
    record_launch::hand_over(Open::Nothing)
}

/// A Record started by the one before it, ended (on Windows).
struct Started(u32);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = Command::new("taskkill").args(["/F", "/PID", &self.0.to_string()]).status();
    }
}

#[test]
fn one_program_at_a_time_has_the_notebooks() {
    // (a socket's path is short, or it can't be one)
    #[cfg(unix)]
    let folder = tempfile::tempdir_in("/tmp").unwrap();
    #[cfg(windows)]
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path();
    // SAFETY: the one test of this program, before it starts a thread.
    unsafe {
        std::env::set_var("HOME", home);
        for unset in ["XDG_DATA_HOME", "RECORD_DATA"] {
            std::env::remove_var(unset);
        }
    }
    std::fs::create_dir_all(data_dir()).unwrap();
    let kept = json!({"notes": "markdown", "records": [{"id": "trip", "name": "Trip", "pages": {"Home": "one"}}]});
    std::fs::write(data_dir().join("records.json"), kept.to_string()).unwrap();
    let socket = home.join("run/host.sock");
    // (its folders and Record's as they are with nothing set: they're to find the same ones)
    let plain = |command: &mut Command| {
        command.env_remove("XDG_DATA_HOME").env_remove("RECORD_DATA").env("BAUDE_UPDATE", "0").env("BAUDE_NO_DOCK", "1");
    };
    let _host = host(home, &socket, plain);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let connection = runtime.block_on(Connection::connect(&Endpoint::Unix(socket), &Identity::default())).unwrap();
    let write = |was: &str, text: &str| runtime.block_on(write(&connection.client, was, text));

    assert!(!write("one", "two").unwrap(), "no Record's running: the host writes it");
    assert_eq!(page(), "two");

    // (a Record there that isn't answering: it may have read them already, and would write over the host's)
    let place = baude_pipe::record_place(&data_dir()).unwrap().unwrap();
    let refused = write("two", "lost").unwrap_err();
    println!("with one that doesn't answer: {refused}");
    assert_eq!(page(), "two");
    drop(place);

    // (nor one that's stuck: its link's there, and nothing's said on it)
    let (tx, never_read) = tokio::sync::mpsc::unbounded_channel();
    let stuck = client_core::lines::Server::listen(listen::socket_path(), "stuck", tx).unwrap();
    println!("with a stuck one: {}", write("two", "lost").unwrap_err());
    assert_eq!(page(), "two");
    // (its end of what was asked with it: on Windows that alone has the link's name)
    drop((stuck, never_read));

    // (one that's starting is waited for, and has the change)
    assert!(listen::take_place().unwrap());
    let starting = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(1));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let server = listen::listen(tx).unwrap();
        let Some(listen::Request::Notes { changes, taken }) = rx.blocking_recv() else { panic!("not a change") };
        assert_eq!(changes.len(), 1);
        taken.send(true).unwrap();
        // (its answer's on its way)
        std::thread::sleep(Duration::from_millis(500));
        drop(server);
    });
    assert!(write("two", "handed").unwrap());
    starting.join().unwrap();
    assert_eq!(page(), "two", "the Record's to write");
    listen::leave_place();

    match std::env::var_os("BAUDE_TEST_RECORD").map(PathBuf::from) {
        Some(record) => with_record(&record, home, plain, write),
        None => println!("the rest skipped: BAUDE_TEST_RECORD names no Record"),
    }
}

fn with_record(record: &Path, home: &Path, plain: impl Fn(&mut Command), write: impl Fn(&str, &str) -> Result<bool, String>) {
    let start = |args: &[&str], act: Option<&str>| {
        let mut command = at_home(record, home);
        plain(&mut command);
        command.arg("--no-theme").args(args).envs(act.map(|act| ("RECORD_ACT", act)));
        Running(command.spawn().unwrap())
    };

    // Two started at the same moment: one's window, and the other's done.
    let mut two = [start(&[], None), start(&["--notebook", "Trip"], None)];
    let done = until("one of two Records handed its start over", || {
        two.iter_mut().position(|r| r.0.try_wait().unwrap().is_some_and(|ended| ended.success()))
    });
    let [first, second] = two;
    let (mut running, _) = if done == 0 { (second, first) } else { (first, second) };
    assert_eq!(until("the other's running", here), running.0.id());

    assert!(write("two", "three").unwrap(), "the Record running makes it");
    assert_eq!(page(), "three");
    // A later start on a notebook goes to it.
    let ended = start(&["--notebook", "Trip"], None).0.wait().unwrap();
    println!("a later start: {ended:?}");
    assert!(ended.success() && running.0.try_wait().unwrap().is_none());
    drop(running);

    assert!(!write("three", "four").unwrap(), "it's gone: the host writes it");
    assert_eq!(page(), "four");

    // ☰ → Restart Record is a new process on Windows alone: one that waits for the next to be up.
    if !cfg!(windows) {
        return;
    }
    // The next doesn't come up (where.exe ends at once): the one before goes on, with what's written meanwhile.
    let where_is = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/where.exe");
    let mut still = start(&[], Some(&format!("restart:{}", where_is.display())));
    until("Record's running", here);
    let (mut was, end, mut by_host) = ("four".to_owned(), Instant::now() + Duration::from_secs(8), 0);
    for n in 0.. {
        let next = format!("page {n}");
        by_host += usize::from(!write(&was, &next).unwrap());
        assert_eq!(page(), next);
        was = next;
        if Instant::now() > end {
            break;
        }
    }
    println!("as a restart failed, {by_host} written by the host");
    assert_eq!(here(), Some(still.0.id()));
    assert!(still.0.try_wait().unwrap().is_none());
    drop(still);

    // The next does: it's the Record here, with what the host wrote.
    let mut before = start(&[], Some("restart"));
    let pid = before.0.id();
    let ended = until("the Record before went", || before.0.try_wait().unwrap());
    assert!(ended.success(), "{ended:?}");
    let now = until("the next is running", here);
    let _next = Started(now);
    println!("restarted: {pid}, then {now}");
    assert_ne!(pid, now);
    assert!(write(&was, "last").unwrap());
    assert_eq!(page(), "last");
}
