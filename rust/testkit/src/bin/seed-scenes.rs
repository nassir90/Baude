//! Seeds a sandboxed host process with the scenes' chats (scenes/scenes.sh runs it in its throwaway
//! HOME): each chat in fixture.json started through the host as a window would, its prompts sent one turn at a time
//! to the fake claude (its answers fixture.json's), a Bash call allowed where a chat says so. Prints {key: chat id}.
//!
//!     seed-scenes SOCKET FIXTURE            # the chats seeded: {key: id}
//!     seed-scenes --answers FIXTURE         # fixture.json's answers, as FAKE_ANSWERS takes them
//!     seed-scenes --account SOCKET          # a fixture subscription (a token account) beside the CLI default

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

struct Host {
    read: BufReader<UnixStream>,
    write: UnixStream,
    req: u64,
    chats: BTreeMap<String, Value>,
}

impl Host {
    fn open(socket: &str) -> Self {
        let stream = UnixStream::connect(socket)
            .unwrap_or_else(|e| die(&format!("can't reach the host at {socket}: {e}")));
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let mut host = Host {
            read: BufReader::new(stream.try_clone().unwrap()),
            write: stream,
            req: 0,
            chats: BTreeMap::new(),
        };
        host.send(json!({"op": "hello", "client": "seed-scenes", "req": 0}));
        host.send(json!({"op": "subscribe", "req": 1}));
        host.req = 10;
        host
    }

    fn send(&mut self, msg: Value) {
        writeln!(self.write, "{msg}")
            .and_then(|()| self.write.flush())
            .unwrap_or_else(|e| die(&format!("the host went: {e}")));
    }

    /// Messages read till until says one's it, the chat listings kept as they come.
    fn pump(
        &mut self,
        timeout: Duration,
        mut until: impl FnMut(&Value, &BTreeMap<String, Value>) -> bool,
    ) -> Value {
        let end = Instant::now() + timeout;
        let mut line = String::new();
        while Instant::now() < end {
            line.clear();
            match self.read.read_line(&mut line) {
                Ok(0) => die("the host closed the connection"),
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(e) => die(&format!("reading from the host: {e}")),
            }
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if msg["op"] == "sessions"
                && let Some(list) = msg["sessions"].as_array()
            {
                for s in list {
                    if let Some(id) = s["id"].as_str() {
                        self.chats.insert(id.to_owned(), s.clone());
                    }
                }
            }
            if until(&msg, &self.chats) {
                return msg;
            }
        }
        die("timed out waiting on the host")
    }

    fn request(&mut self, mut msg: Value) -> Value {
        self.req += 1;
        let req = self.req;
        msg["req"] = json!(req);
        let op = msg["op"].clone();
        self.send(msg);
        let reply = self.pump(Duration::from_secs(60), |m, _| m["req"] == req);
        if reply["op"] == "error" || reply["op"] == "refused" {
            die(&format!("{op}: {reply}"));
        }
        reply
    }
}

fn die(text: &str) -> ! {
    eprintln!("seed-scenes: {text}");
    std::process::exit(1)
}

fn fixture(path: &str) -> Value {
    let text = std::fs::read(path).unwrap_or_else(|e| die(&format!("{path}: {e}")));
    serde_json::from_slice(&text).unwrap_or_else(|e| die(&format!("{path}: {e}")))
}

fn seed(socket: &str, fixture_path: &str) {
    let fixture = fixture(fixture_path);
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| die("no HOME"));
    let mut host = Host::open(socket);
    let mut ids = serde_json::Map::new();
    for chat in fixture["chats"].as_array().cloned().unwrap_or_default() {
        let folder_key = chat["folder"].as_str().unwrap_or_default();
        let folder = home.join(fixture["folders"][folder_key].as_str().unwrap_or_default());
        std::fs::create_dir_all(&folder).ok();
        let prompts: Vec<String> = chat["prompts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect();
        let mut start = json!({"op": "start", "cwd": folder.display().to_string(), "title": chat["title"],
                               "prompt": prompts.first().cloned().unwrap_or_default(), "attach": true,
                               "answers": true, "mode": "default"});
        if let Some(model) = chat["model"].as_str() {
            start["model"] = json!(model);
        }
        let started = host.request(start);
        let sid = started["session"]["id"]
            .as_str()
            .unwrap_or_else(|| die("a start answered with no chat"))
            .to_owned();
        // (a Bot's made one once it's started: start takes no bot)
        if let Some(bot) = chat["bot"].as_str() {
            host.request(json!({"op": "bot", "session": sid, "bot": {"name": bot}}));
        }
        ids.insert(
            chat["key"].as_str().unwrap_or_default().to_owned(),
            json!(sid),
        );
        for (n, prompt) in prompts.iter().enumerate() {
            if n > 0 {
                host.request(json!({"op": "input", "session": sid,
                    "msg": {"type": "user", "message": {"role": "user", "content": prompt}}}));
            }
            if chat["allow"] == true {
                let s = sid.clone();
                let asked = host.pump(Duration::from_secs(60), |m, _| {
                    m["op"] == "claude"
                        && m["session"] == s.as_str()
                        && m["msg"]["type"] == "control_request"
                });
                let request = &asked["msg"];
                host.request(json!({"op": "input", "session": sid, "msg": {"type": "control_response", "response": {
                    "subtype": "success", "request_id": request["request_id"],
                    "response": {"behavior": "allow", "updatedInput": request["request"]["input"]}}}}));
            }
            let (s, want) = (sid.clone(), n as u64 + 1);
            host.pump(Duration::from_secs(90), |_, chats| {
                chats.get(&s).is_some_and(|c| {
                    matches!(c["state"].as_str(), Some("idle" | "stopped"))
                        && c["prompts"].as_u64().unwrap_or(0) >= want
                })
            });
        }
        // (each a little later than the last: the sidebar's order is when each was last used)
        std::thread::sleep(Duration::from_millis(300));
    }
    println!("{}", Value::Object(ids));
}

fn account(socket: &str) {
    let mut host = Host::open(socket);
    host.req = 1;
    host.send(
        json!({"op": "accounts", "what": "add", "provider": "claude", "name": "Work",
                     "token": "sk-ant-oat01-fixture-token", "req": 2}),
    );
    let got = host.pump(Duration::from_secs(30), |m, _| m["req"] == 2);
    println!(
        "fixture account: {}",
        got["error"].as_str().unwrap_or("added")
    );
}

/// The fixture token account's limits as a turn of its last said them, five minutes ago (usage_seen.json in the host's
/// state dir, keyed by its id): its card's bars with "Last update 5m ago" (P523-1).
fn seen(socket: &str, state: &str) {
    let mut host = Host::open(socket);
    host.req = 1;
    host.send(json!({"op": "accounts", "what": "list", "req": 3}));
    let got = host.pump(Duration::from_secs(30), |m, _| m["req"] == 3);
    let Some(id) = got["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"] == "Work")
        .and_then(|a| a["id"].as_str())
    else {
        println!("no fixture account to have seen");
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let seen = now - 300.0;
    let kept = json!({id: {
        "five_hour": {"percent": 42.0, "resets": now + 2.0 * 3600.0, "seen": seen},
        "seven_day": {"percent": 18.0, "resets": now + 3.0 * 86400.0, "seen": seen},
    }});
    let path = std::path::Path::new(state).join("usage_seen.json");
    std::fs::write(&path, kept.to_string()).expect("usage_seen.json");
    println!("fixture account: seen");
}

/// A task of the Bot chat session's, run now, waiting on a press in the Inbox (baudetask.inbox): a run waiting for
/// input, for days if it must (P516-1).
fn asking(socket: &str, session: &str) {
    if std::env::var("ASKING").as_deref() == Ok("form") {
        let script = r###"import baudetask
baudetask.inbox("## Nightly build\n\nChoose the build settings.", ["Build", "Cancel"], title="Nightly build", form=[
    {"name":"tests", "label":"Run tests", "type":"bool", "default":True},
    {"name":"publish", "label":"Publish preview", "type":"bool"},
    {"name":"target", "label":"Platform", "type":"choice", "choices":["Linux", "macOS", "Windows"]},
    {"name":"jobs", "label":"Workers", "type":"number", "default":2},
    {"name":"notes", "label":"Notes", "type":"text"}
]).wait()
"###;
        return ask_with(socket, session, "nightly", "Nightly build", script);
    }
    let script = "import baudetask\nbaudetask.inbox(\"Ship tonight's build?\", [\"Ship\", \"Hold\"]).wait()\n";
    ask_with(socket, session, "nightly", "Nightly build", script);
}

/// The Bot's task "Launch posters", run now, two asks raised with pictures (a picture in its body, picture buttons,
/// one only listed), waiting on a press: the Inbox's Pictures (P892-1).
fn pictures(socket: &str, session: &str) {
    let script = r#"import baudetask, struct, zlib
def png(w, h, top, bottom):
    rows = []
    for y in range(h):
        c = bytes(round(t + (b - t) * y / (h - 1)) for t, b in zip(top, bottom))
        rows.append(b"\x00" + c * w)
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xffffffff)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(rows))) + chunk(b"IEND", b""))
first = baudetask.inbox("Which poster for the launch?\n\n![The blue one](blue.png)",
                        [{"label": "Blue", "picture": "blue.png"}, {"label": "Amber", "picture": "amber.png"}],
                        title="Launch poster",
                        pictures={"blue.png": png(320, 200, (52, 101, 164), (26, 50, 90)),
                                  "amber.png": png(320, 200, (245, 190, 70), (200, 110, 30)),
                                  "sketch.png": png(200, 320, (120, 180, 120), (40, 90, 60))})
baudetask.inbox("The banner for the site, as drawn:\n\n![Banner](banner.png)", ["Use it", "Redo"], title="Site banner",
                pictures={"banner.png": png(480, 160, (180, 90, 160), (90, 40, 120))})
import os
if os.environ.get("SCENE_VIDEO"):  # (VIDEO=<an .mp4>: an ask that plays it)
    baudetask.inbox("The intro animation, as cut:\n\n![Intro](intro.mp4)", ["Keep it", "Recut"], title="Intro animation",
                    pictures={"intro.mp4": os.environ["SCENE_VIDEO"]})
if os.environ.get("SCENE_STILLS"):  # (STILLS=<a folder of .png>: an ask with them all, for what drawing them takes)
    stills = {n: os.path.join(os.environ["SCENE_STILLS"], n) for n in sorted(os.listdir(os.environ["SCENE_STILLS"]))}
    baudetask.inbox("Every page, as drawn", ["Good", "Redo"], title="Every page", pictures=stills)
first.wait()
"#;
    ask_with(socket, session, "posters", "Launch posters", script);
}

/// A task of the Bot chat session's set and run now, till its run asks (a person, in the Inbox).
fn ask_with(socket: &str, session: &str, id: &str, name: &str, script: &str) {
    let mut host = Host::open(socket);
    // (a desktop host takes no Bot as a chat starts: made one here)
    host.request(json!({"op": "bot", "session": session, "bot": {"name": "Juniper"}}));
    host.request(json!({"op": "tasks", "session": session,
                        "set": {"id": id, "name": name, "runtime": "python", "script": script}}));
    let started = host.request(json!({"op": "run_task", "session": session, "id": id}));
    let run = started["run"]["id"].as_str().unwrap_or_default().to_owned();
    // (till its run's raised its ask and waits: asking)
    for _ in 0..60 {
        let got = host.request(json!({"op": "task_run", "session": session, "run": run}));
        match got["run"]["status"].as_str() {
            Some("asking") => {
                println!("fixture task: asking");
                return;
            }
            Some("running") | None => std::thread::sleep(Duration::from_millis(500)),
            Some(other) => die(&format!("the fixture task's run {other}: {got}")),
        }
    }
    die("the fixture task's run never asked");
}

/// A chat whose agent asked its person in the Inbox (fake-claude's ASKPERSON): the ask shown in the chat under its
/// call (P662-1). Its id said.
fn ask_chat(socket: &str, cwd: &str) {
    let mut host = Host::open(socket);
    let started = host.request(json!({"op": "start", "cwd": cwd, "title": "Release notes", "prompt": "ASKPERSON about the release notes",
                                      "attach": true, "answers": true, "mode": "default"}));
    let sid = started["session"]["id"].as_str().unwrap_or_else(|| die("a start answered with no chat")).to_owned();
    // (till its turn's over: the ask raised, its call in the chat)
    let s = sid.clone();
    host.pump(Duration::from_secs(30), |m, _| m["op"] == "claude" && m["session"] == s.as_str() && m["msg"]["type"] == "result");
    println!("{sid}");
}

/// A chat at work on a long command (fake-claude's STEPS, FAKE_STEP_S long), a message queued for it meanwhile:
/// Send now's scene (P546-1). Its id said.
fn steps(socket: &str, cwd: &str) {
    let mut host = Host::open(socket);
    let started = host.request(json!({"op": "start", "cwd": cwd, "title": "Build the release", "prompt": "Build it in STEPS", "model": "sonnet",
                                      "attach": true, "answers": true, "mode": "default"}));
    let sid = started["session"]["id"].as_str().unwrap_or_else(|| die("a start answered with no chat")).to_owned();
    // (its first command running)
    let s = sid.clone();
    host.pump(Duration::from_secs(30), |m, _| {
        m["op"] == "claude" && m["session"] == s.as_str() && m["msg"]["type"] == "assistant"
            && m["msg"]["message"]["content"][0]["type"] == "tool_use"
    });
    host.request(json!({"op": "queue", "session": sid, "add": [
        {"id": "6f1c2a4e-5b7d-4e8a-9c3f-2d1b0a9e8f7c", "text": "Also update the changelog", "content": "Also update the changelog"}]}));
    println!("{sid}");
}

/// A chat whose agent waits for its questions' answers (fake-claude's QUESTION). Its id said.
fn question(socket: &str, cwd: &str) {
    let mut host = Host::open(socket);
    let started = host.request(json!({"op": "start", "cwd": cwd, "title": "Dock categories", "prompt": "QUESTION about the dock", "model": "sonnet",
                                      "attach": true, "answers": true, "mode": "default"}));
    let sid = started["session"]["id"].as_str().unwrap_or_else(|| die("a start answered with no chat")).to_owned();
    let s = sid.clone();
    host.pump(Duration::from_secs(60), |m, _| {
        m["op"] == "claude" && m["session"] == s.as_str() && m["msg"]["type"] == "assistant"
            && m["msg"]["message"]["content"][0]["type"] == "tool_use"
    });
    println!("{sid}");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--answers", path] => println!("{}", fixture(path)["answers"]),
        ["--account", socket] => account(socket),
        ["--seen", socket, state] => seen(socket, state),
        ["--asking", socket, session] => asking(socket, session),
        ["--pictures", socket, session] => pictures(socket, session),
        ["--steps", socket, cwd] => steps(socket, cwd),
        ["--question", socket, cwd] => question(socket, cwd),
        ["--ask-chat", socket, cwd] => ask_chat(socket, cwd),
        [socket, path] => seed(socket, path),
        _ => die("usage: seed-scenes SOCKET FIXTURE | --answers FIXTURE | --account SOCKET | --seen SOCKET STATE | --asking SOCKET SESSION | --steps SOCKET CWD"),
    }
}
