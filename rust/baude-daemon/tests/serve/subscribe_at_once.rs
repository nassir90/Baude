//! Apps that subscribe while others do and the chats change: each is answered, and none is left with an old list.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{ask, serve};

const CHATS: usize = 40;
const APPS: usize = 6;
const RENAMES: usize = 60;

fn id(n: usize) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

/// An app that takes changes: the titles of the chats as it's been told them, and how many subscribes it's had answered.
struct App {
    reader: BufReader<UnixStream>,
    titles: BTreeMap<String, String>,
    answered: usize,
}

impl App {
    fn open(socket: &Path) -> Self {
        let stream = UnixStream::connect(socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        Self { reader: BufReader::new(stream), titles: BTreeMap::new(), answered: 0 }
    }

    fn subscribe(&mut self) {
        writeln!(self.reader.get_mut(), "{}", json!({"op": "subscribe", "changes": true, "req": 7})).unwrap();
    }

    /// What it's told next, taken as an app takes it.
    fn hear(&mut self) {
        let mut line = String::new();
        assert!(self.reader.read_line(&mut line).expect("told in time") > 0, "the host hung up");
        let said: Value = serde_json::from_str(&line).unwrap();
        if said["op"] != "sessions" {
            return;
        }
        if let Some(all) = said["sessions"].as_array() {
            assert_eq!(all.len(), CHATS, "every chat in each answer");
            self.titles.clear();
        }
        self.answered += usize::from(said["req"] == 7);
        for chat in ["sessions", "changed"].iter().filter_map(|k| said[k].as_array()).flatten() {
            self.titles.insert(chat["id"].as_str().unwrap().to_owned(), chat["title"].as_str().unwrap_or_default().to_owned());
        }
    }
}

#[test]
fn every_app_ends_up_with_the_chats_as_they_are() {
    let home = tempfile::tempdir().unwrap();
    let socket: PathBuf = home.path().join("run/host.sock");
    let sessions = home.path().join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    for n in 0..CHATS {
        let meta = json!({"id": id(n), "cwd": home.path(), "title": format!("Chat {n}"), "created": n});
        std::fs::write(sessions.join(format!("{}.json", id(n))), meta.to_string()).unwrap();
    }
    let _daemon = serve(home, &socket);
    let (done, over) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::Ordering::SeqCst);
    let last: BTreeMap<String, String> =
        (0..CHATS).map(|n| (id(n), (0..RENAMES).rev().find(|r| r % CHATS == n).map_or(format!("Chat {n}"), |r| format!("Renamed {r}")))).collect();
    /// (the apps told to stop however this ends: one that failed would leave them asking for ever)
    struct Stop<'a>(&'a std::sync::atomic::AtomicBool);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    std::thread::scope(|scope| {
        let _stop = Stop(&done);
        for _ in 0..APPS {
            scope.spawn(|| {
                let mut app = App::open(&socket);
                let mut asked = 0;
                while !done.load(over) {
                    app.subscribe();
                    asked += 1;
                    while app.answered < asked {
                        app.hear();
                    }
                }
                // (nothing more asked: what's still to be told it comes by itself)
                let end = Instant::now() + Duration::from_secs(8);
                while app.titles != last {
                    assert!(Instant::now() < end, "left with an old list");
                    app.hear();
                }
            });
        }
        let mut stream = UnixStream::connect(&socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        for r in 0..RENAMES {
            let line = json!({"op": "rename", "session": id(r % CHATS), "title": format!("Renamed {r}"), "req": r}).to_string();
            assert_ne!(ask(&mut stream, &mut reader, &line)["op"], "error");
            std::thread::sleep(Duration::from_millis(40));
        }
    });
}
