//! A run on another host, and what the model proxy carries there, against a host that says what each test has it say:
//! what this end tells it, and what the chat (or the program that asked) is told.

use std::path::Path;

use serde_json::{Value, json};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::UnixListener, task::JoinHandle};

use super::*;

/// What the other host does next: says a line, or waits for one of this end's.
enum Step {
    Say(Value),
    Text(&'static str),
    Hear,
}
use Step::{Hear, Say, Text};

/// The relay and the hello, answered by a host named name (none: it doesn't say).
fn met(server: Value) -> Vec<Step> {
    vec![
        Hear,
        Say(json!({"op": "ping"})),
        Say(json!({"op": "relayed", "req": 0, "to": "far"})),
        Hear,
        Say(json!({"op": "hello", "server": server, "later": [1]})),
        Hear,
    ]
}

/// A host's socket whose one connection goes by steps, then says no more (closed, if close; else read to its end).
/// What it was told, once this end's gone.
fn host(dir: &Path, steps: Vec<Step>, close: bool) -> (PathBuf, JoinHandle<Vec<Value>>) {
    let socket = dir.join("host.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let told = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut lines = BufReader::new(r).lines();
        let mut told = vec![];
        for step in steps {
            let line = match step {
                Say(v) => v.to_string(),
                Text(t) => t.to_owned(),
                Hear => {
                    let heard = timeout(Duration::from_secs(20), lines.next_line()).await;
                    told.push(serde_json::from_str(&heard.expect("told in time").unwrap().expect("a line")).unwrap());
                    continue;
                }
            };
            let _ = w.write_all(format!("{line}\n").as_bytes()).await;
        }
        if close {
            return told;
        }
        while let Ok(Some(line)) = lines.next_line().await {
            told.push(serde_json::from_str(&line).unwrap());
        }
        told
    });
    (socket, told)
}

fn start(socket: PathBuf, dir: &Path) -> Start {
    let echo = crate::codex::McpServerSpec { command: Some("/bin/cat".into()), ..Default::default() };
    let gone = crate::codex::McpServerSpec { command: Some("/no/such/server".into()), ..Default::default() };
    Start {
        sid: "chat".into(),
        member: "far-member".into(),
        cwd: dir.to_owned(),
        env: HashMap::new(),
        servers: [("echo".to_owned(), echo), ("gone".to_owned(), gone)].into(),
        host_tools: vec![],
        ask_for: wire::Agent { req: Some(Some(1.into())), model: Some("pi/m".into()), ..Default::default() },
        pi: None,
        socket,
        calls_tools: true,
    }
}

/// The run's events to its end, and its exit code.
async fn events(start: Start, say: Vec<Input>) -> (Vec<Value>, Option<i32>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (input, commands) = mpsc::unbounded_channel();
    for i in say {
        let _ = input.send(i);
    }
    tokio::spawn(run(start, 7, tx, commands));
    let mut said = vec![];
    loop {
        match timeout(Duration::from_secs(20), rx.recv()).await.expect("the run ends").unwrap() {
            Event::Message(sid, key, msg) => {
                assert_eq!((sid.as_str(), key), ("chat", 7));
                said.push(msg);
            }
            Event::Exit(_, _, code) => return (said, code),
        }
    }
}

#[tokio::test]
async fn what_the_far_run_says_reaches_the_chat_and_its_servers_run_here() {
    let dir = tempfile::tempdir().unwrap();
    let mut steps = met(json!({"name": "Attic", "id": "far", "models": "not a list"}));
    steps.extend([
        Say(json!({"op": "agent_started", "req": 1, "run": "r"})),
        Say(json!({"op": "ping"})),
        Say(json!({"op": "mcp_open", "conn": 3, "name": "echo"})),
        Say(json!({"op": "mcp", "conn": 3, "line": "{\"id\": 1}"})),
        Hear, // (what was typed as it was reached)
        Hear, // (its line, echoed)
        Say(json!({"op": "mcp_open", "conn": 4, "name": "unknown"})),
        Hear,
        Say(json!({"op": "mcp_open", "conn": 5, "name": "gone"})),
        Hear,
        Say(json!({"op": "mcp", "conn": 9, "line": "nobody's"})),
        Say(json!({"op": "mcp_close", "conn": 3})),
        Say(json!({"op": "out", "line": "not json"})),
        Say(json!({"op": "out", "line": "[1]"})),
        Say(json!({"op": "out", "line": "{\"type\": \"stream_event\", \"n\": 1.50, \"event\": {\"name\": \"mcp__host__Read\", \"list\": [\"mcp__host__Edit\", {\"tool_name\": \"mcp__host__Write\", \"other\": \"mcp__host__Read\"}]}}"})),
        Say(json!({"op": "err", "line": "a warning"})),
        Say(json!({"op": "err"})),
        Say(json!({"op": "something_newer", "x": 1})),
        Say(json!({"op": "exit", "code": 3})),
    ]);
    let (socket, told) = host(dir.path(), steps, false);
    let (said, code) = events(
        start(socket, dir.path()),
        vec![Input::Message(json!({"type": "user", "n": 1}))],
    )
    .await;
    assert_eq!(code, Some(3));
    let texts: Vec<&str> = said.iter().filter(|m| m["type"] == "_stderr").map(|m| m["text"].as_str().unwrap()).collect();
    assert_eq!(texts.len(), 5, "{said:?}");
    assert!(texts[0].contains("/no/such/server"), "{texts:?}");
    assert_eq!(texts[1], "not json");
    assert!(texts[2].contains("Attic") && texts[2].contains("Gone"), "{texts:?}");
    assert_eq!((texts[3], texts[4]), ("a warning", ""));
    let warned: Vec<Option<&Value>> = said.iter().filter(|m| m["type"] == "_stderr").map(|m| m.get("warn")).collect();
    assert_eq!(warned, [None, None, Some(&json!(true)), None, None]);
    let streamed: Vec<String> = said.iter().filter(|m| m["type"] == "stream_event").map(Value::to_string).collect();
    assert_eq!(
        streamed,
        [r#"{"type":"stream_event","n":1.50,"event":{"name":"Read","list":["Edit",{"tool_name":"Write","other":"mcp__host__Read"}]}}"#]
    );
    assert_eq!(said.len(), 6, "{said:?}");
    let told = told.await.unwrap();
    assert_eq!(told[0], json!({"op": "relay", "to": "far-member", "req": 0}));
    assert_eq!(told[1], json!({"op": "hello", "client": "tool", "version": constants::VERSION}));
    assert_eq!(told[2], json!({"op": "agent", "req": 1, "model": "pi/m"}));
    assert_eq!(told[3]["op"], "in");
    assert_eq!(serde_json::from_str::<Value>(told[3]["line"].as_str().unwrap()).unwrap(), json!({"type": "user", "n": 1}));
    assert_eq!(told[4], json!({"op": "mcp", "conn": 3, "line": "{\"id\": 1}"}));
    assert_eq!(told[5], json!({"op": "mcp_close", "conn": 4}));
    assert_eq!(told[6], json!({"op": "mcp_close", "conn": 5}));
}

#[tokio::test]
async fn a_run_told_to_stop_while_its_reached_is_told_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut steps = met(json!(null));
    steps.extend([Say(json!({"op": "agent_started"})), Hear, Say(json!({"op": "exit", "code": null}))]);
    let (socket, told) = host(dir.path(), steps, false);
    let (said, code) = events(start(socket, dir.path()), vec![Input::Stop(true)]).await;
    assert_eq!((said, code), (vec![], Some(1)));
    assert_eq!(told.await.unwrap()[3], json!({"op": "close"}));
}

#[tokio::test]
async fn a_host_that_wont_or_goes_is_said() {
    // (what it says once it's asked, the host's hello, whether it goes then; what the chat's told, all of it)
    let cases: Vec<(Vec<Step>, &[&str])> = vec![
        ({ let mut s = met(json!({"name": "Attic"})); s.push(Say(json!({"op": "error", "req": 1, "error": "no pi", "detail": "here"}))); s }, &["Attic", "no pi: here"]),
        ({ let mut s = met(json!({})); s.push(Say(json!({"op": "error", "req": 1, "error": "no pi"}))); s }, &["far-memb", "no pi"]),
        ({ let mut s = met(json!({"name": ""})); s.push(Say(json!({"op": "what"}))); s }, &["far-memb"]),
        ({ let mut s = met(json!({"name": 5})); s.push(Say(json!({"op": "agent_started"}))); s }, &[]),
        (vec![Hear, Say(json!({"op": "error", "req": 0, "error": "no way there"}))], &["far-memb", "no way there"]),
        // (a newer host's code: its words are still said)
        ({ let mut s = met(json!({"name": "Attic"})); s.push(Say(json!({"op": "error", "req": 1, "error": "not now", "detail": "ask", "code": "newer"}))); s }, &["Attic", "not now: ask"]),
        (vec![Hear, Say(json!({"op": "error", "error": "no way", "detail": null, "denied": "newer"}))], &["no way"]),
        (vec![Hear, Text("not json")], &["far-memb", "didn't answer"]),
        (vec![Hear, Say(json!({"op": "relayed"})), Hear, Say(json!({"op": "error", "error": "who?"}))], &["isn't a Baude host"]),
        (vec![Hear, Say(json!({"op": "relayed"})), Hear, Text("[]")], &["far-member didn't answer"]),
    ];
    for (steps, wants) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (socket, told) = host(dir.path(), steps, true);
        let (said, code) = events(start(socket, dir.path()), vec![]).await;
        told.await.unwrap();
        assert_eq!((said.len(), code), (1, Some(1)), "{said:?}");
        for want in wants {
            assert!(said[0]["text"].as_str().unwrap().contains(want), "{want}: {said:?}");
        }
        assert_eq!(said[0].get("warn"), None);
    }
}

/// A notice of the program there (said) taken.
fn take(pi: &mut PiSession, said: Value, owned: bool) -> bool {
    given::read_as::<PiNotice>(&said).is_ok_and(|notice| pi.take(notice, owned))
}

#[test]
fn pi_adds_to_its_session_here() {
    let dir = tempfile::tempdir().unwrap();
    let new = || PiSession {
        root: dir.path().to_owned(),
        sid: "s1".into(),
        cwd: dir.path().join("work"),
        path: None,
        lines: vec![],
        stamp: Default::default(),
        whole: false,
    };
    let mut pi = new();
    let head = json!({"type": "session", "version": 3, "id": "s1", "timestamp": "2026-01-02T03:04:05.678Z", "cwd": "/there", "x": 1.50});
    let say = |from: Value, entries: Value| json!({"type": "system", "subtype": "baude_pi_session", "header": head, "from": from, "entries": entries});
    assert!(!take(&mut pi, say(json!(1), json!([])), true), "entries missing before it");
    assert!(!take(&mut pi, say(json!(null), json!([])), true));
    assert!(!take(&mut pi, say(json!(0), json!(null)), true));
    assert!(!take(&mut pi, say(json!(0), json!([{"a": 1}])), false), "not its owner's");
    assert!(take(&mut pi, say(json!(0), json!([{"type": "message", "n": 1.50}])), true));
    assert!(take(&mut pi, say(json!(1), json!([{"b": 2}])), true));
    let file = dir.path().join("2026-01-02T03-04-05-678Z_s1.jsonl");
    let read = |f: &Path| -> Vec<Value> {
        fs::read_to_string(f).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    };
    let mut here = head.clone();
    here["cwd"] = json!(dir.path().join("work"));
    assert_eq!(read(&file), [here.clone(), json!({"type": "message", "n": 1.50}), json!({"b": 2})]);
    // (taken up again, as it's on disk; pi going back over an entry writes it whole)
    let mut again = new();
    again.load();
    assert_eq!((again.path.as_deref(), again.lines.len()), (Some(file.as_path()), 2));
    assert!(take(&mut again, say(json!(1), json!([{"c": 3}])), true));
    assert_eq!(read(&file), [here, json!({"type": "message", "n": 1.50}), json!({"c": 3})]);
    // (begun again there: beside it, not over it)
    let mut later = say(json!(0), json!([]));
    later["header"]["timestamp"] = json!("2027");
    assert!(take(&mut again, later, true));
    assert!(file.exists() && dir.path().join("2027_s1.jsonl").exists());
    let packed = pack(dir.path(), &["2027_s1".into()]).unwrap();
    assert_eq!(packed.keys().collect::<Vec<_>>(), ["2027_s1.jsonl"]);
}

/// What the proxy answers a request (its line and headers, then its body), whole.
async fn asked(proxy: &crate::meshproxy::Proxy, line: &str, body: &str) -> String {
    let at = proxy.url.trim_start_matches("http://").trim_end_matches("/mesh");
    let mut s = tokio::net::TcpStream::connect(at).await.unwrap();
    let head = format!(
        "{line} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nX-Other: no\r\nRange: bytes=0-1\r\nContent-Length: {}\r\n\r\n{body}",
        proxy.key,
        body.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    let mut out = vec![];
    let _ = timeout(Duration::from_secs(20), s.read_to_end(&mut out)).await.unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn the_proxy_carries_a_request_there_and_its_answer_back() {
    let far = "3f2b8c1e-0000-4000-8000-000000000001";
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let head = |status: Value, headers: Value| Say(json!({"op": "infer_head", "req": 1, "status": status, "headers": headers}));
    type Case = (String, &'static str, Vec<Step>, Option<Value>, &'static [&'static str], &'static [&'static str]);
    let cases: Vec<Case> = vec![
        (
            format!("POST /mesh/{far}/ollama/v1/chat?x=1"),
            "{\"a\": 1}",
            vec![
                head(json!(201), json!({"Content-Type": "text/plain", "X-Secret": "s", "Content-Length": "5"})),
                Say(json!({"op": "ping"})),
                Say(json!({"op": "infer_data", "req": 1, "data": b64("hel")})),
                Say(json!({"op": "infer_data", "req": 1})),
                Say(json!({"op": "infer_data", "req": 1, "data": b64("lo")})),
                Say(json!({"op": "infer_end", "req": 1})),
            ],
            Some(json!({"op": "infer", "req": 1, "provider": "ollama", "method": "POST", "path": "/v1/chat?x=1",
                        "headers": {"Content-Type": "application/json"}, "body": b64("{\"a\": 1}")})),
            &["HTTP/1.1 201", "content-type: text/plain", "hel", "lo", "\r\n0\r\n"],
            &["X-Secret", "x-secret"],
        ),
        (
            format!("GET /files/{far}/a/b"),
            "",
            vec![
                head(json!(206), json!({"Content-Range": "bytes 0-1/9", "Accept-Ranges": "bytes", "Location": "/elsewhere"})),
                Say(json!({"op": "infer_data", "data": b64("ab")})),
                Say(json!({"op": "error", "error": "gone"})),
            ],
            Some(json!({"op": "files", "req": 1, "method": "GET", "path": "/a/b", "headers": {"Range": "bytes=0-1"}})),
            &["HTTP/1.1 206", "content-range: bytes 0-1/9", "accept-ranges: bytes", "location: /elsewhere", "ab"],
            &["\r\n0\r\n"],
        ),
        (
            format!("HEAD /files/{far}/a"),
            "",
            vec![head(json!(200), json!({"Content-Length": "9"}))],
            Some(json!({"op": "files", "req": 1, "method": "HEAD", "path": "/a", "headers": {"Range": "bytes=0-1"}})),
            &["HTTP/1.1 200", "content-length: 9"],
            &[],
        ),
        (
            format!("GET /mesh/{far}/ollama/v1/models"),
            "",
            vec![Say(json!({"op": "error", "req": 1, "error": "access denied", "detail": "providers"}))],
            Some(json!({"op": "infer", "req": 1, "provider": "ollama", "method": "GET", "path": "/v1/models",
                        "headers": {"Content-Type": "application/json"}, "body": ""})),
            &["HTTP/1.1 502", r#"{"error":{"message":"access denied: providers"}}"#],
            &[],
        ),
        (
            format!("GET /mesh/{far}/ollama/v1/models"),
            "",
            vec![Text("nonsense")],
            None,
            &["HTTP/1.1 502", r#"{"error":{"message":"Attic went"}}"#],
            &[],
        ),
        (format!("GET /mesh/{far}/ollama/x"), "", vec![head(json!(null), json!({})), Say(json!({"op": "infer_end"}))], None, &["HTTP/1.1 502"], &[]),
    ];
    for (line, body, answer, want, has, lacks) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut steps = met(json!({"name": "Attic"}));
        steps.extend(answer);
        let (socket, told) = host(dir.path(), steps, true);
        let proxy = crate::meshproxy::Proxy::start(socket).unwrap();
        let got = asked(&proxy, &line, body).await;
        for s in has {
            assert!(got.contains(s), "{line}: {s:?} in {got}");
        }
        for s in lacks {
            assert!(!got.contains(s), "{line}: {s:?} not in {got}");
        }
        let told = told.await.unwrap();
        assert_eq!(told[0], json!({"op": "relay", "to": far, "req": 0}));
        if let Some(want) = want {
            assert_eq!(told[2], want);
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let proxy = crate::meshproxy::Proxy::start(dir.path().join("none.sock")).unwrap();
    assert!(asked(&proxy, "GET /mesh/nobody!/ollama/x", "").await.contains("404"));
    assert!(asked(&proxy, "GET /else", "").await.contains("404"));
}
