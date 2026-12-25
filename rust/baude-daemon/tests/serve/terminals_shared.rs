//! A terminal an app opens and a chat's own tools attach to: an app's requests are answered without the host's lock,
//! the tools' under it, and it's one terminal.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use super::serve;

struct Viewer {
    stream: UnixStream,
    lines: BufReader<UnixStream>,
}

impl Viewer {
    fn open(socket: &Path, hello: Value) -> Self {
        let stream = UnixStream::connect(socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut me = Self { lines: BufReader::new(stream.try_clone().unwrap()), stream };
        assert_ne!(me.ask(1, hello)["op"], "error");
        me
    }

    fn say(&mut self, req: u64, mut asked: Value) {
        asked["req"] = json!(req);
        writeln!(self.stream, "{asked}").unwrap();
    }

    /// The next said to req.
    fn next(&mut self, req: u64) -> Value {
        loop {
            let mut line = String::new();
            assert_ne!(self.lines.read_line(&mut line).expect("answered in time"), 0, "the host let it go");
            let said: Value = serde_json::from_str(&line).unwrap();
            if said["req"] == req {
                return said;
            }
        }
    }

    fn ask(&mut self, req: u64, asked: Value) -> Value {
        self.say(req, asked);
        self.next(req)
    }

    fn types(&mut self, text: &str) {
        self.say(90, json!({"op": "terminal_in", "data": STANDARD.encode(text)}));
    }

    /// What the terminal asked for as req writes, till it has said this.
    fn sees(&mut self, req: u64, text: &str) -> String {
        let mut seen = String::new();
        while !seen.contains(text) {
            let said = self.next(req);
            assert_eq!(said["op"], "terminal_out", "{said}, having seen {seen:?}");
            seen += &String::from_utf8(STANDARD.decode(said["data"].as_str().unwrap()).unwrap()).unwrap();
        }
        seen
    }
}

#[test]
fn what_an_app_opens_a_chats_own_tools_attach_to() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let sessions = home.path().join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let chat = "00000000-0000-4000-8000-000000000001";
    let meta = json!({"id": chat, "cwd": home.path(), "title": "Tea", "created": 1});
    std::fs::write(sessions.join(format!("{chat}.json")), meta.to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let own = json!({"op": "hello", "client": "baude", "here": true});
    let (mut app, mut other) = (Viewer::open(&socket, own.clone()), Viewer::open(&socket, own));
    let mut tools = Viewer::open(&socket, json!({"op": "hello", "as": chat}));

    let echo = "stty -echo; echo ready; while read x; do echo got $x; done";
    let opened = app.ask(2, json!({"op": "terminal", "argv": ["/bin/sh", "-c", echo], "title": "Echo"}));
    assert_eq!((&opened["op"], &opened["title"]), (&json!("terminal_opened"), &json!("Echo")), "{opened}");
    let id = opened["id"].clone();
    app.sees(2, "ready");
    app.types("one\n");
    app.sees(2, "got one");

    // (what it wrote so far first, then what it writes to both, in the order it was typed)
    let attached = tools.ask(3, json!({"op": "terminal", "attach": id}));
    assert_eq!((&attached["op"], &attached["id"]), (&json!("terminal_opened"), &id));
    assert!(tools.sees(3, "got one").contains("ready"));
    tools.types("two\n");
    app.sees(2, "got two");
    app.types("three\n");
    let (to_app, to_tools) = (app.sees(2, "got three"), tools.sees(3, "got three"));
    assert!(!to_app.contains("two") && to_tools.contains("got two"), "{to_app:?} {to_tools:?}");
    let listed = |by: &mut Viewer| by.ask(4, json!({"op": "terminals"}))["terminals"].clone();
    assert_eq!((listed(&mut other)[0]["viewers"].clone(), listed(&mut tools)[0]["viewers"].clone()), (json!(2), json!(2)));

    // (the same refusals to both)
    for by in [&mut app, &mut tools] {
        let again = by.ask(5, json!({"op": "terminal"}));
        assert_eq!(again["op"], "error", "{again}");
    }
    for asked in [json!({"op": "terminal", "attach": "none"}), json!({"op": "terminal_in", "data": "YQ=="})] {
        assert_eq!(other.ask(6, asked)["op"], "error");
    }

    // (an app that goes leaves it running for the others; closed, its program's hung up and it's gone)
    drop(app);
    let end = Instant::now() + Duration::from_secs(10);
    while listed(&mut other)[0]["viewers"] != 1 {
        assert!(Instant::now() < end, "the app that went is still attached");
        std::thread::sleep(Duration::from_millis(20));
    }
    tools.types("four\n");
    tools.sees(3, "got four");
    tools.say(7, json!({"op": "terminal_close"}));
    let end = Instant::now() + Duration::from_secs(10);
    while listed(&mut other) != json!([]) {
        assert!(Instant::now() < end, "closed, and still there");
        std::thread::sleep(Duration::from_millis(20));
    }
}
