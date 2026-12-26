//! Several people on one mesh, between real host processes: Ada's machine, Sam's, invited to it, and Mina's, invited
//! only to Sam's. What each may see and do on Ada's is what Ada gave them, however their request got there.
#![cfg(unix)]

mod lab;

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    time::Duration,
};

use lab::Lab;
use serde_json::{Value, json};

/// Claude Code as far as a host can tell: what it was started with is kept, each thing asked of it is done, and each
/// message is answered.
const CLAUDE: &str = r#"#!/bin/sh
{ printf 'START'; for a in "$@"; do printf ' %s' "$a"; done; echo; env | sed 's/^/ENV /'; } >> "LOG"
while IFS= read -r line; do
    printf '%s\n' "$line" >> "LOG"
    case "$line" in
      *control_request*)
        id=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
        echo '{"type":"control_response","response":{"request_id":"'$id'","subtype":"success","response":{}}}' ;;
      *'"type":"user"'*)
        echo '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":100,"output_tokens":20}}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"ok","usage":{"input_tokens":100,"output_tokens":20}}' ;;
    esac
done
"#;

struct People {
    lab: Lab,
    /// Ada's machine, as a member.
    ada: String,
    /// Each one's operator id.
    ada_op: String,
    sam_op: String,
    mina_op: String,
}

impl People {
    /// Sam's machine is invited to Ada's with a level, and Mina's to Sam's.
    fn new(level: &str) -> People {
        let lab = Lab::new();
        let work = lab.home("ada").join("work");
        fs::create_dir_all(&work).unwrap();
        let cli = lab.home("ada").join("claude");
        fs::write(&cli, CLAUDE.replace("LOG", &lab.home("ada").join("agent.log").display().to_string())).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let named = |name: &str, shown: &str| {
            lab.host(name, true);
            let got = lab.ask(name, None, &json!({"op": "operator_set", "name": shown, "req": 1})).unwrap();
            assert_eq!(got["operator"]["name"], shown, "{got}");
            got["operator"]["id"].as_str().unwrap().to_owned()
        };
        let (ada_op, sam_op, mina_op) = (named("ada", "Ada"), named("sam", "Sam"), named("mina", "Mina"));
        let people = People { ada: lab.id("ada"), lab, ada_op, sam_op, mina_op };
        let code = people.invite("ada", level);
        let got = people.lab.ask("sam", None, &json!({"op": "operator_join", "code": code, "req": 1})).unwrap();
        assert_eq!(got["operator"]["name"], "Ada", "Sam's told whose machine they joined: {got}");
        let used = people.lab.ask("mina", None, &json!({"op": "operator_join", "code": code, "req": 1})).unwrap();
        assert_eq!(used["op"], "error", "an invitation's used once: {used}");
        let code = people.invite("sam", "baude_read");
        let got = people.lab.ask("mina", None, &json!({"op": "operator_join", "code": code, "req": 1})).unwrap();
        assert_eq!(got["operator"]["name"], "Sam", "{got}");
        people.lab.until(20, "Mina's machine heard of Ada's", || people.lab.hops("mina", "ada").is_some());
        people
    }

    fn invite(&self, host: &str, level: &str) -> String {
        let got = self.lab.ask(host, None, &json!({"op": "operator_invite", "level": level, "req": 1})).unwrap();
        got["code"].as_str().unwrap_or_else(|| panic!("{got}")).to_owned()
    }

    /// The answer of Ada's machine to somebody's request, from their own.
    fn ask(&self, who: &str, msg: Value) -> Value {
        let member = (who != "ada").then_some(self.ada.as_str());
        self.lab.ask(who, member, &msg).unwrap_or_else(|e| panic!("{who}: {e}\n{}", self.lab.logs()))
    }

    fn done(&self, who: &str, msg: Value) -> Value {
        let got = self.ask(who, msg.clone());
        assert_ne!(got["op"], "error", "{who}: {msg}\n{got}\n{}", self.lab.logs());
        got
    }

    #[track_caller]
    fn denied(&self, who: &str, msg: Value) {
        let got = self.ask(who, msg.clone());
        assert_eq!(got["code"], "access_denied", "{who}: {msg}\n{got}");
    }

    fn start(&self, who: &str, more: Value) -> Value {
        let mut msg = json!({"op": "start", "prompt": "hello", "cwd": self.lab.home("ada").join("work"), "req": 1});
        msg.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.ask(who, msg)
    }

    /// The chats of Ada's machine as they're listed to somebody.
    fn listed(&self, who: &str) -> Vec<Value> {
        self.done(who, json!({"op": "subscribe", "req": 1}))["sessions"].as_array().cloned().unwrap_or_default()
    }

    fn can(&self, who: &str, sid: &str) -> Option<String> {
        self.listed(who).iter().find(|s| s["id"] == sid).map(|s| s["can"].as_str().unwrap_or("not said").to_owned())
    }

    fn set(&self, what: Value) -> Value {
        let mut msg = json!({"op": "access_set", "req": 1});
        msg.as_object_mut().unwrap().extend(what.as_object().unwrap().clone());
        self.done("ada", msg)
    }

    fn says(sid: &str, text: &str) -> Value {
        json!({"op": "input", "session": sid, "req": 1,
            "msg": {"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}})
    }

    fn log(&self) -> String {
        fs::read_to_string(self.lab.home("ada").join("agent.log")).unwrap_or_default()
    }

    fn idle(&self, sid: &str) {
        self.lab.until(20, "its turn over", || {
            self.listed("ada").iter().any(|s| s["id"] == sid && (s["state"] == "idle" || s["state"] == "stopped"))
        });
    }
}

fn id(started: &Value) -> String {
    started["session"]["id"].as_str().unwrap_or_else(|| panic!("{started}")).to_owned()
}

#[test]
fn each_has_what_they_were_given_and_no_more() {
    let p = People::new("baude_read");
    let chat = id(&p.start("ada", json!({})));
    let sam = format!("operator:{}", p.sam_op);
    let mina = format!("operator:{}", p.mina_op);

    // Sam reads, and that's all
    assert_eq!(p.can("sam", &chat).as_deref(), Some("read"));
    p.done("sam", json!({"op": "attach", "session": chat, "req": 1}));
    p.denied("sam", People::says(&chat, "rm everything"));
    p.denied("sam", json!({"op": "start", "prompt": "hello", "req": 1}));
    p.denied("sam", json!({"op": "delete", "session": chat, "req": 1}));
    p.denied("sam", json!({"op": "terminal", "argv": ["/bin/sh"], "title": "sh", "req": 1}));
    p.denied("sam", json!({"op": "access_set", "who": sam, "level": "host_write", "req": 1}));

    // Mina's in the mesh through Sam's machine: nothing of Ada's is theirs, not even that there's a chat
    assert!(p.listed("mina").is_empty());
    p.denied("mina", json!({"op": "attach", "session": chat, "req": 1}));

    // one chat shared with Mina to ask of
    p.set(json!({"session": chat, "who": mina, "share": "ask"}));
    assert_eq!(p.can("mina", &chat).as_deref(), Some("ask"));
    p.denied("mina", People::says(&chat, "rm everything"));
    let other = id(&p.start("ada", json!({"title": "Payroll"})));
    assert_eq!(p.listed("mina").len(), 1, "only the one that's shared");
    p.denied("mina", json!({"op": "attach", "session": other, "req": 1}));

    // what taking Sam's level away would do, without doing it
    let tried = p.done("ada", json!({"op": "access_explain", "set": {"who": sam, "level": "none"}, "req": 1}));
    let lost = tried["changes"].as_array().unwrap().iter().find(|c| c["who"] == sam).unwrap_or_else(|| panic!("{tried}"));
    assert_eq!((&lost["was"], &lost["now"]), (&json!("baude_read"), &json!("none")));
    assert!(!lost["loses"].as_array().unwrap().is_empty(), "{lost}");
    assert_eq!(p.can("sam", &chat).as_deref(), Some("read"), "nothing's changed by trying");

    // taken away, and put back by undoing it
    let took = p.set(json!({"who": sam, "level": "none"}));
    assert!(p.listed("sam").is_empty());
    p.denied("sam", json!({"op": "attach", "session": chat, "req": 1}));
    p.set(json!({"undo": took["change"]["id"]}));
    assert_eq!(p.can("sam", &chat).as_deref(), Some("read"));

    // and it's all still so after a restart
    p.lab.kill("ada");
    p.lab.host("ada", true);
    p.lab.until(40, "Sam's machine back", || {
        p.lab.ask_within("sam", Some(&p.ada), &json!({"op": "hello", "client": "tool", "version": 57, "req": 1}), Duration::from_secs(2)).is_ok()
    });
    assert_eq!(p.can("sam", &chat).as_deref(), Some("read"));
    assert_eq!(p.can("mina", &chat).as_deref(), Some("ask"));
    let state = p.done("ada", json!({"op": "access", "req": 1}))["state"].take();
    assert_eq!(state["owner"], json!(p.ada_op));

    // Sam's machine unlinked: what its own id was given goes with it, in a chat too
    let machine = format!("machine:{}", p.lab.id("sam"));
    p.set(json!({"who": machine, "level": "host_read"}));
    p.set(json!({"session": chat, "who": machine, "share": "write"}));
    p.done("ada", json!({"op": "unlink", "id": p.lab.id("sam"), "req": 1}));
    let left = p.done("ada", json!({"op": "access", "session": chat, "req": 1}));
    assert!(!json!([left["state"]["grants"], left["chat"]["shares"]]).to_string().contains(&machine), "{left}");
    assert!(left["chat"]["shares"].to_string().contains(&mina), "Mina's stays: {left}");
}

#[test]
fn an_agent_is_no_way_past_its_starters_level() {
    let p = People::new("baude_write");
    let adas = id(&p.start("ada", json!({})));
    p.idle(&adas);
    assert!(!p.log().contains("--settings {\"permissions"), "Ada's own agent isn't held");

    // what would give Sam a shell on Ada's machine
    for more in [
        json!({"mode": "bypassPermissions"}),
        json!({"allowed_tools": ["Bash"]}),
        json!({"env": {"PATH": "/tmp"}}),
        json!({"cwd": p.lab.home("ada")}),
        json!({"cwd": p.lab.home("ada").join(".ssh")}),
    ] {
        let got = p.start("sam", more.clone());
        assert_eq!(got["op"], "error", "{more}\n{got}");
    }

    fs::write(p.lab.home("ada").join("agent.log"), "").unwrap();
    let sams = p.start("sam", json!({}));
    let chat = id(&sams);
    p.idle(&chat);
    let log = p.log();
    let start = log.lines().find(|l| l.starts_with("START")).unwrap_or_else(|| panic!("{log}"));
    assert!(start.contains("\"failIfUnavailable\":true"), "it runs in a sandbox: {start}");
    assert!(start.contains("Library/Keychains") && start.contains(".claude/.credentials.json"), "{start}");
    assert!(start.contains("--strict-mcp-config") && start.contains("--setting-sources  --"), "nobody's own settings: {start}");
    let env: Vec<&str> = log.lines().filter(|l| l.starts_with("ENV BAUDE_")).collect();
    assert!(!env.iter().any(|l| l.contains("SOCKET") || l.contains("RUNTIME")), "no way to the host's socket: {env:?}");

    // it's Sam's, on Ada's machine
    let listed = p.listed("ada").into_iter().find(|s| s["id"] == chat.as_str()).unwrap();
    assert_eq!(listed["operator"], json!(p.sam_op));
    assert_eq!(listed["policy"]["sandbox"], "workspace", "{listed}");
    assert_eq!(p.can("sam", &chat).as_deref(), Some("write"));
    p.done("sam", People::says(&chat, "again"));

    // a file sent with a message is where a sandboxed agent may read it: not in the host's own state
    let attach = |sid: &str| json!({"op": "attach_file", "session": sid, "id": "aaaaaaaa-0000-4000-8000-000000000001", "name": "beds.csv",
        "size": 2, "data": "aGk=", "sha256": "8f434346648f6b96df89dda901c5176b10a6d83961dd3c1ac88b59b2dc327aa4", "req": 1});
    let path = |got: Value| got["path"].as_str().unwrap_or_else(|| panic!("{got}")).to_owned();
    let (sent, own) = (path(p.done("sam", attach(&chat))), path(p.done("ada", attach(&adas))));
    let state = own.split_once("/attachments/").unwrap().0;
    assert_eq!(fs::read_to_string(&sent).unwrap(), "hi");
    assert!(start.contains(&format!("{state}\"")) && !sent.starts_with(&format!("{state}/")), "{sent} {state}");
    p.denied("sam", attach(&adas));

    // a picture its agent shows by its file is one it could read: none of the host's private folders, however it's named
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x03\x08\x06\0\0\0";
    let work = p.lab.home("ada").join("work");
    let (open, hidden, link) = (work.join("plan.png"), std::path::Path::new(state).join("hidden.png"), work.join("link.png"));
    fs::write(&open, png).unwrap();
    fs::write(&hidden, png).unwrap();
    std::os::unix::fs::symlink(&hidden, &link).unwrap();
    let shows = |sid: &str, file: &std::path::Path| {
        let mut tools = BufReader::new(UnixStream::connect(p.lab.socket("ada")).unwrap());
        tools.get_ref().set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut told = |msg: Value| {
            writeln!(tools.get_mut(), "{msg}").unwrap();
            let mut line = String::new();
            while tools.read_line(&mut line).expect("told in time") > 0 {
                let got: Value = serde_json::from_str(&line).unwrap();
                if got["req"] == msg["req"] {
                    return got;
                }
                line.clear();
            }
            panic!("the host hung up");
        };
        told(json!({"op": "hello", "client": "tool", "as": sid, "req": 1}));
        told(json!({"op": "inbox_raise", "session": sid, "body": "This one?", "buttons": [{"label": "OK"}],
            "pictures": [{"name": "plan.png", "path": file}], "req": 2}))
    };
    assert_eq!(shows(&chat, &open)["op"], "inbox_raised");
    for file in [&hidden, &link] {
        let refused = shows(&chat, file);
        assert!(refused["op"] == "error" && refused.to_string().contains("plan.png: Host Write"), "{refused}");
    }
    assert_eq!(shows(&adas, &hidden)["op"], "inbox_raised", "Ada's own may");

    // Ada's stays Ada's: asked of, not written to
    assert_eq!(p.can("sam", &adas).as_deref(), Some("ask"));
    let refused = p.ask("sam", People::says(&adas, "rm everything"));
    assert_eq!((&refused["code"], &refused["denied"]), (&json!("access_denied"), &json!("host_write")), "{refused}");
    assert!(refused["detail"].as_str().unwrap().contains("shared with you"), "a share would do: {refused}");
    p.denied("sam", json!({"op": "set_cwd", "session": adas, "cwd": "/tmp", "req": 1}));

    // an agent with no sandbox, started while its starter had Host Write, is stopped once they haven't, and has one next
    let sam = format!("operator:{}", p.sam_op);
    p.set(json!({"who": sam, "level": "host_write"}));
    let free = id(&p.start("sam", json!({"title": "Free"})));
    p.idle(&free);
    fs::write(p.lab.home("ada").join("agent.log"), "").unwrap();
    p.done("sam", People::says(&free, "still the same agent"));
    p.idle(&free);
    assert!(!p.log().contains("START"), "{}", p.log());
    p.set(json!({"who": sam, "level": "baude_write"}));
    p.done("sam", People::says(&free, "and now"));
    p.lab.until(20, "it's started again", || p.log().contains("and now"));
    let log = p.log();
    assert!(log.lines().any(|l| l.starts_with("START") && l.contains("\"failIfUnavailable\":true")), "{log}");
    p.idle(&free);

    // a level taken away holds for what's already running
    p.set(json!({"who": format!("operator:{}", p.sam_op), "level": "baude_read"}));
    p.idle(&chat);
    p.denied("sam", People::says(&chat, "once more"));
}

#[test]
fn a_message_says_whose_it_is_and_the_agent_is_told() {
    let p = People::new("baude_read");
    let chat = id(&p.start("ada", json!({})));
    p.idle(&chat);
    p.set(json!({"session": chat, "who": format!("operator:{}", p.sam_op), "share": "write"}));
    p.done("sam", People::says(&chat, "and the tests?"));
    p.lab.until(20, "the agent told", || p.log().contains("and the tests?"));
    let line = p.log().lines().find(|l| l.contains("and the tests?")).unwrap().to_owned();
    assert!(line.contains("This is from Sam on sam, not from Ada, whose chat it is."), "{line}");
    let senders = p.done("ada", json!({"op": "senders", "session": chat, "req": 1}));
    let by: Vec<&Value> =
        senders["senders"].as_object().unwrap_or_else(|| panic!("{senders}")).values().filter(|s| s["kind"] == "operator").collect();
    assert!(by.iter().any(|s| s["operator"] == json!(p.sam_op)), "{senders}");
    // (nobody says it's somebody else's)
    let mut forged = People::says(&chat, "it's me, Ada");
    forged["msg"]["_sender"] = json!({"kind": "operator", "operator": p.ada_op, "name": "Ada"});
    p.ask("sam", forged);
    p.idle(&chat);
    let senders = p.done("ada", json!({"op": "senders", "session": chat, "req": 1}));
    let as_ada = senders["senders"].as_object().unwrap().values().filter(|s| s["operator"] == json!(p.ada_op)).count();
    assert!(as_ada <= 1, "only Ada's own first message: {senders}");
}

/// A task's script is run as the machine's user: by its schedule, only while whoever wrote it may do that there.
#[test]
fn a_schedule_doesnt_outlive_its_writers_level() {
    let p = People::new("host_write");
    let bot = id(&p.start("ada", json!({"title": "Fern"})));
    p.idle(&bot);
    p.done("ada", json!({"op": "bot", "session": bot, "bot": {"name": "Fern"}, "req": 1}));
    let ran = p.lab.home("ada").join("ran");
    let task = json!({"id": "beds", "name": "Beds", "runtime": "shell", "script": format!("echo ran >> '{}'", ran.display()),
        "triggers": [{"id": "often", "kind": "schedule", "every": 5}]});
    let set = p.done("sam", json!({"op": "tasks", "session": bot, "set": task, "req": 1}));
    assert!(!set.to_string().contains("set_by"), "kept, not said: {set}");
    fn find(dir: &std::path::Path) -> Option<std::path::PathBuf> {
        fs::read_dir(dir).ok()?.flatten().find_map(|e| {
            if e.path().is_dir() { find(&e.path()) } else { Some(e.path()).filter(|p| p.ends_with("tasks/tasks.json")) }
        })
    }
    let file = find(&p.lab.home("ada")).expect("the Bot's tasks");
    let kept = || serde_json::from_str::<Value>(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(kept()["tasks"][0]["set_by"]["operator"], json!(p.sam_op));

    // due now, once as each is
    let due = |p: &People| {
        p.lab.kill("ada");
        let mut all = kept();
        all["tasks"][0]["triggers"][0]["next"] = json!(1.0);
        fs::write(&file, all.to_string()).unwrap();
        p.lab.host("ada", true);
    };
    due(&p);
    p.lab.until(20, "it's run while Sam may", || ran.exists());
    fs::remove_file(&ran).unwrap();
    p.set(json!({"who": format!("operator:{}", p.sam_op), "level": "baude_write"}));
    due(&p);
    let why = || p.done("ada", json!({"op": "tasks", "session": bot, "req": 1}))["tasks"][0]["triggers"][0]["error"].to_string();
    p.lab.until(20, "it's held back, and why", || why().contains("Sam"));
    assert!(why().contains("Host Write") && !ran.exists(), "{}", why());

    // Ada saves it: it's Ada's, and runs
    p.done("ada", json!({"op": "tasks", "session": bot, "set": task, "req": 1}));
    assert!(kept()["tasks"][0]["set_by"].is_null());
    due(&p);
    p.lab.until(20, "it's run as Ada's", || ran.exists());
}

/// A connection kept open, as an app's is.
struct App(BufReader<UnixStream>);

impl App {
    fn open(p: &People, who: &str) -> App {
        let out = UnixStream::connect(p.lab.socket(who)).unwrap();
        out.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut app = App(BufReader::new(out));
        if who != "ada" {
            app.tell(json!({"op": "relay", "to": p.ada, "req": 0}));
            app.until(|m| m["op"] == "relayed");
        }
        app.tell(json!({"op": "subscribe", "req": 1}));
        app.until(|m| m["op"] == "sessions");
        app
    }

    fn tell(&mut self, msg: Value) {
        writeln!(self.0.get_mut(), "{msg}").unwrap();
    }

    fn until(&mut self, matches: impl Fn(&Value) -> bool) -> Value {
        loop {
            let mut line = String::new();
            assert!(self.0.read_line(&mut line).expect("told in time") > 0, "the host hung up");
            let got: Value = serde_json::from_str(&line).unwrap();
            assert_ne!(got["op"], "error", "{got}");
            if matches(&got) {
                return got;
            }
        }
    }

    /// Who's said to be at an app, once it's as wanted.
    fn sees(&mut self, who: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        self.until(|m| m["op"] == "presence" && m["people"].as_array().is_some_and(|all| all.iter().any(|p| p["name"] == who && wanted(p))))
    }
}

#[test]
fn whos_there_and_writing_is_seen_by_those_who_read_the_chat() {
    let p = People::new("baude_read");
    let chat = id(&p.start("ada", json!({})));
    let secret = id(&p.start("ada", json!({"title": "Payroll"})));
    p.set(json!({"session": chat, "who": format!("operator:{}", p.mina_op), "share": "read"}));
    let (mut ada, mut sam, mut mina) = (App::open(&p, "ada"), App::open(&p, "sam"), App::open(&p, "mina"));
    sam.tell(json!({"op": "presence_set", "session": chat, "typing": true}));
    for app in [&mut ada, &mut mina] {
        let got = app.sees("Sam", |p| p["session"] == chat.as_str() && p["typing"] == true);
        assert!(!got.to_string().contains(&secret));
    }
    // in a chat Mina can't read: about, and no more
    sam.tell(json!({"op": "presence_set", "session": secret, "typing": true}));
    ada.sees("Sam", |p| p["session"] == secret.as_str());
    let got = mina.sees("Sam", |p| p["session"].is_null());
    assert!(!got.to_string().contains(&secret), "{got}");
    // gone with the app
    drop(sam);
    ada.until(|m| m["op"] == "presence" && !m.to_string().contains("\"Sam\""));
}
