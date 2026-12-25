//! A chat's transcript, size and subagents asked for by an app, and by a chat's own tools: the same answers, an app's
//! made without the host's lock.

use std::{
    io::BufReader,
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

use serde_json::{Value, json};

use super::{ask, serve};

const CHATS: [&str; 2] = ["00000000-0000-4000-8000-000000000001", "00000000-0000-4000-8000-000000000002"];

fn open(socket: &Path, hello: Value) -> impl FnMut(Value) -> Value {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut said = move |mut asked: Value| {
        asked["req"] = json!(1);
        ask(&mut stream, &mut reader, &asked.to_string())
    };
    assert_ne!(said(hello)["op"], "error");
    said
}

#[test]
fn an_app_reads_what_a_chats_own_tools_do() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let sessions = home.path().join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let mut sizes = Vec::new();
    for (n, id) in CHATS.iter().enumerate() {
        let transcript = home.path().join(format!("{id}.jsonl"));
        let lines: String = (0..5 + n)
            .map(|i| json!({"type": "user", "uuid": format!("{i}"), "sessionId": id, "message": {"role": "user", "content": format!("line {i} of {n}")}}).to_string() + "\n")
            .collect();
        sizes.push(lines.len());
        std::fs::write(&transcript, lines).unwrap();
        let meta = json!({"id": id, "cwd": home.path(), "title": format!("Chat {n}"), "created": n, "path": transcript});
        std::fs::write(sessions.join(format!("{id}.json")), meta.to_string()).unwrap();
    }
    let _daemon = serve(home, &socket);
    let mut app = open(&socket, json!({"op": "hello", "client": "baude", "here": true}));
    let mut tools = open(&socket, json!({"op": "hello", "as": CHATS[1]}));
    let gone = "00000000-0000-4000-8000-000000000009";
    for id in CHATS.iter().chain([&gone]) {
        for op in ["transcript", "chat_size", "subagents"] {
            let asked = json!({"op": op, "session": id});
            let (to_app, to_tools) = (app(asked.clone()), tools(asked));
            assert_eq!(to_app, to_tools, "{op} of {id}");
            assert_eq!(to_app["op"] == "error", *id == gone, "{to_app}");
        }
    }
    // (each its own, and the whole of it)
    for (id, size) in CHATS.iter().zip(sizes) {
        let read = app(json!({"op": "transcript", "session": id}));
        assert_eq!((&read["session"], &read["size"], &read["next"]), (&json!(id), &json!(size), &json!(size)));
    }
    // (one deleted is gone for the next that asks, on another connection too)
    let deleted = tools(json!({"op": "delete", "session": CHATS[0]}));
    assert_ne!(deleted["op"], "error", "{deleted}");
    assert_eq!(app(json!({"op": "transcript", "session": CHATS[0]}))["op"], "error");
}
