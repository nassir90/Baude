//! A Bot's browser shown elsewhere: on a phone, what its tools ask carried there and back; in an Emission pane, its
//! frames and what the pane says back.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    time::Duration,
};

use serde_json::{Value, json};

use super::{Daemon, serve};

const BOT: &str = "00000000-0000-4000-8000-000000000001";
/// Its browser's profile, by its id.
const PROFILE: &str = "43811a21-5213-5d4a-8d54-766e8bbe1464";

struct App {
    to: UnixStream,
    from: BufReader<UnixStream>,
}

impl App {
    fn new(socket: &Path) -> Self {
        let to = UnixStream::connect(socket).unwrap();
        to.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut app = Self { from: BufReader::new(to.try_clone().unwrap()), to };
        app.say(json!({"op": "hello", "client": "baude", "here": true, "req": 0}));
        app.next("hello");
        app
    }

    fn say(&mut self, message: Value) {
        writeln!(self.to, "{message}").unwrap();
    }

    fn next(&mut self, op: &str) -> Value {
        self.told(&[op])
    }

    /// The next message with one of ops.
    fn told(&mut self, ops: &[&str]) -> Value {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            assert!(std::time::Instant::now() < end, "no {ops:?}");
            let mut line = String::new();
            assert!(self.from.read_line(&mut line).unwrap() > 0, "the host's gone, waiting for {ops:?}");
            let said: Value = serde_json::from_str(&line).unwrap();
            if ops.iter().any(|op| said["op"] == *op) {
                return said;
            }
            assert_ne!(said["op"], "error", "waiting for {ops:?}: {said}");
        }
    }
}

fn host() -> (Daemon, std::path::PathBuf, std::path::PathBuf) {
    let home = tempfile::tempdir().unwrap();
    // (as the host is given it: a profile's socket is named after its folder's path)
    let at = home.path().to_owned();
    let socket = home.path().join("run/host.sock");
    let sessions = at.join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let meta = json!({"id": BOT, "cwd": at, "title": "Tea", "created": 1, "bot": {"name": "Brewer"}});
    std::fs::write(sessions.join(format!("{BOT}.json")), meta.to_string()).unwrap();
    (serve(home, &socket), socket, at)
}

#[test]
fn a_bots_browser_on_a_phone_is_asked_there() {
    let (_daemon, socket, _) = host();
    let (mut phone, mut other, mut tools) = (App::new(&socket), App::new(&socket), App::new(&socket));
    phone.say(json!({"op": "emission_serve", "bot": BOT, "on": true, "req": 1}));
    assert_eq!(phone.next("emission_serving")["on"], true);
    let ask = |tools: &mut App, req: i64| tools.say(json!({"op": "emission", "bot": {"id": BOT}, "call": {"op": "tabs"}, "req": req}));
    // (two at once, answered the other way round, and one by a connection that wasn't asked)
    ask(&mut tools, 2);
    let first = phone.next("emission_call");
    assert_eq!((&first["bot"]["id"], &first["call"]["op"]), (&json!(BOT), &json!("tabs")));
    ask(&mut tools, 3);
    let second = phone.next("emission_call");
    assert_ne!(first["id"], second["id"]);
    other.say(json!({"op": "emission_answer", "id": first["id"], "result": {"tabs": "not yours"}}));
    other.say(json!({"op": "hello", "client": "baude", "here": true, "req": 9}));
    other.next("hello");
    phone.say(json!({"op": "emission_answer", "id": second["id"], "result": {"tabs": "second"}}));
    phone.say(json!({"op": "emission_answer", "id": first["id"], "result": {"tabs": "first"}}));
    let mut answers = [tools.next("emission"), tools.next("emission")];
    answers.sort_by_key(|said| said["req"].as_i64());
    assert_eq!(answers.map(|said| said["result"]["tabs"].clone()), [json!("first"), json!("second")]);
    // (another phone shows it: the first's told, and what was asked of it fails)
    ask(&mut tools, 4);
    phone.next("emission_call");
    other.say(json!({"op": "emission_serve", "bot": BOT, "on": true, "req": 5}));
    assert_eq!(phone.next("emission_unserved")["bot"], BOT);
    assert_eq!(tools.next("error")["req"], 4);
    // (a phone gone: the same)
    ask(&mut tools, 6);
    other.next("emission_call");
    drop(other);
    assert_eq!(tools.next("error")["req"], 6);
}

#[test]
fn a_pane_is_shown_a_bots_browser_and_says_it_has_each_frame() {
    let (_daemon, socket, home) = host();
    // (a stand-in for its Emission: it answers info, then a watch with a frame for each one the pane says it has)
    let key = baude_pipe::profile_key(&home.join("data/baude/emission"), PROFILE);
    let path = baude_pipe::profile_socket(&home.join("run").canonicalize().unwrap(), &key).unwrap();
    let browser = UnixListener::bind(&path).unwrap();
    let (over, watch_over) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in browser.incoming() {
            let (mut to, over) = (stream.unwrap(), over.clone());
            std::thread::spawn(move || {
                let mut from = BufReader::new(to.try_clone().unwrap()).lines();
                let asked: Value = serde_json::from_str(&from.next().unwrap().unwrap()).unwrap();
                if asked["op"] != "watch" {
                    writeln!(to, "{}", json!({"ok": true})).unwrap();
                    return;
                }
                let mut frame = 1;
                // (a watch that's refused is closed at once)
                while writeln!(to, "{}", json!({"frame": frame, "w": 4, "h": 2, "jpeg": "AAAA"})).is_ok() {
                    let Some(Ok(said)) = from.next() else { break };
                    assert_eq!(serde_json::from_str::<Value>(&said).unwrap()["ack"], frame, "{said}");
                    frame += 1;
                }
                let _ = over.send(frame);
            });
        }
    });
    let mut pane = App::new(&socket);
    pane.say(json!({"op": "emission_watch", "bot": {"id": BOT}, "req": 1}));
    // (asked twice at once: one watch, and the other refused)
    pane.say(json!({"op": "emission_watch", "bot": {"id": BOT}, "req": 2}));
    let any = ["emission_frame", "emission_watching", "error"];
    let mut said = [pane.told(&any), pane.told(&any), pane.told(&any)];
    said.sort_by_key(|said| said["op"].to_string());
    assert_eq!([&said[0]["op"], &said[1]["op"], &said[2]["op"]], any, "{said:?}");
    // (another once it's shown: refused, the first going on)
    pane.say(json!({"op": "emission_watch", "bot": {"id": BOT}, "req": 3}));
    assert_eq!(pane.next("error")["req"], 3);
    for frame in 1..=20 {
        let shown = if frame == 1 { said[0].clone() } else { pane.next("emission_frame") };
        assert_eq!(shown["frame"], frame, "{shown}");
        pane.say(json!({"op": "emission_watch_say", "line": {"ack": frame}}));
    }
    // (its pane gone with a frame not said to be had, so no other's sent: the browser's told, as its line closes)
    pane.next("emission_frame");
    drop(pane);
    let shown = std::iter::repeat_with(|| watch_over.recv_timeout(Duration::from_secs(20))).find(|n| !matches!(n, Ok(1)));
    // (a long folder's socket is in /tmp, not in it)
    std::fs::remove_file(&path).unwrap();
    assert_eq!(shown.unwrap().unwrap(), 21);
}
