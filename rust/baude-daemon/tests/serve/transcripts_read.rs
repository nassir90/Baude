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

/// The same for what else is read: files, folders, Git, a Bot's docs, themes. (Each asked of a chat, a Bot, and one
/// that isn't there.)
#[test]
fn an_app_reads_files_and_docs_as_a_chats_own_tools_do() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let (state, work) = (home.path().join("state"), home.path().join("work"));
    let sessions = state.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::create_dir_all(work.join("inner")).unwrap();
    std::fs::write(work.join("tea.txt"), "Assam\n").unwrap();
    std::fs::write(home.path().join("linked.txt"), "Oolong\n").unwrap();
    std::fs::write(home.path().join("private.txt"), "no one's\n").unwrap();
    let transcript = home.path().join("t.jsonl");
    let linked = home.path().join("linked.txt");
    let line = json!({"type": "assistant", "uuid": "1", "message": {"role": "assistant", "content": [{"type": "text", "text": format!("See [it]({})", linked.display())}]}});
    std::fs::write(&transcript, format!("{line}\n")).unwrap();
    let [bot, chat] = CHATS;
    for (id, name) in [(bot, Some("Brewer")), (chat, None)] {
        let mut meta = json!({"id": id, "cwd": work, "title": "Tea", "created": 1, "path": transcript});
        if let Some(name) = name {
            meta["bot"] = json!({"name": name});
        }
        std::fs::write(sessions.join(format!("{id}.json")), meta.to_string()).unwrap();
    }
    let _daemon = serve(home, &socket);
    let mut app = open(&socket, json!({"op": "hello", "client": "baude", "here": true}));
    let mut tools = open(&socket, json!({"op": "hello", "as": chat}));
    let written = app(json!({"op": "bot_docs", "session": bot, "action": "write", "path": "Home.md", "text": "# Leaves"}));
    assert_eq!(written["op"], "bot_docs", "{written}");
    let file = |path: &Path| json!({"op": "read_file", "session": chat, "path": path});
    let gone = "00000000-0000-4000-8000-000000000009";
    let mut same = |asked: Value| {
        let (to_app, to_tools) = (app(asked.clone()), tools(asked.clone()));
        assert_eq!(to_app, to_tools, "{asked}");
        to_app
    };
    // (a file in a chat's folder, one its transcript links, and neither)
    assert_eq!(same(file(&work.join("tea.txt")))["data"], "QXNzYW0K");
    assert_eq!(same(file(&linked))["data"], "T29sb25nCg==");
    for refused in [linked.with_file_name("private.txt"), work.join("inner"), work.join("none"), "tea.txt".into()] {
        let said = same(file(&refused));
        assert!(said["error"].is_string() && said["data"].is_null(), "{said}");
    }
    for asked in [
        json!({"op": "list_dir", "path": work}),
        json!({"op": "git", "cwd": work, "session": chat, "what": "status"}),
        json!({"op": "themes"}),
        json!({"op": "bot_docs", "session": "shared", "action": "list"}),
        json!({"op": "memory", "session": "shared"}),
    ] {
        same(asked);
    }
    for id in [bot, chat, gone] {
        for asked in [
            json!({"op": "memory", "session": id}),
            json!({"op": "bot_docs", "session": id, "action": "list"}),
            json!({"op": "bot_docs", "session": id, "action": "read", "path": "Home.md"}),
            json!({"op": "bookmarks", "session": id}),
            json!({"op": "senders", "session": id}),
        ] {
            let said = same(asked);
            assert!(id != gone || said["op"] == "error", "{said}");
        }
    }
    assert_eq!(same(json!({"op": "memory", "session": bot}))["text"], "# Leaves");
    // (a Bot deleted: no request after it brings its docs' folder back)
    let folders = || std::fs::read_dir(state.join("bots")).unwrap().filter(|entry| entry.as_ref().unwrap().path().is_dir()).count();
    assert_eq!(folders(), 1);
    assert_eq!(same(json!({"op": "bot_docs", "session": bot, "action": "list"}))["op"], "bot_docs");
    assert_ne!(tools(json!({"op": "delete", "session": bot}))["op"], "error");
    assert_eq!(app(json!({"op": "memory", "session": bot}))["op"], "error");
    assert_eq!(folders(), 0);
}

/// The same for the Inbox: its list and an ask's picture, as they are once each change to an ask is answered.
#[test]
fn an_app_reads_the_inbox_as_a_chats_own_tools_do() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let sessions = home.path().join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let chat = CHATS[0];
    let meta = json!({"id": chat, "cwd": home.path(), "title": "Tea", "created": 1});
    std::fs::write(sessions.join(format!("{chat}.json")), meta.to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let mut app = open(&socket, json!({"op": "hello", "client": "baude", "here": true}));
    let mut tools = open(&socket, json!({"op": "hello", "as": chat}));
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let mut raised = |body: &str| {
        let ask = json!({"op": "inbox_raise", "session": chat, "body": body, "buttons": [{"label": "OK"}],
            "pictures": [{"name": "leaf.png", "data": png}]});
        let said = tools(ask);
        said["ask"].as_str().unwrap_or_else(|| panic!("{said}")).to_owned()
    };
    let (first, second) = (raised("Which tea?"), raised("How strong?"));
    let mut same = |asked: Value| {
        let (to_app, to_tools) = (app(asked.clone()), tools(asked.clone()));
        assert_eq!(to_app, to_tools, "{asked}");
        to_app
    };
    let listed = |said: &Value| said["asks"].as_array().unwrap().iter().map(|ask| ask["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(listed(&same(json!({"op": "inbox"}))), [first.clone(), second.clone()]);
    let picture = |ask: &str, version: i64, name: &str| json!({"op": "inbox_picture", "ask": ask, "version": version, "name": name});
    let shown = same(picture(&first, 1, "leaf.png"));
    assert_eq!(shown["data"], png, "{shown}");
    for none in [picture("none", 1, "leaf.png"), picture(&first, 2, "leaf.png"), picture(&first, 1, "none.png")] {
        assert_eq!(same(none)["op"], "error");
    }
    let revised = tools(json!({"op": "inbox_revise", "ask": first, "body": "Which leaves?"}));
    assert_ne!(revised["op"], "error", "{revised}");
    let withdrawn = tools(json!({"op": "inbox_withdraw", "ask": second, "session": chat}));
    assert_ne!(withdrawn["op"], "error", "{withdrawn}");
    let now = app(json!({"op": "inbox"}));
    assert_eq!(listed(&now), [first, second]);
    assert_eq!(now["asks"][0]["versions"].as_array().unwrap().len(), 2, "{now}");
    assert_eq!(now["asks"][1]["status"], "withdrawn", "{now}");
}

/// The same for a Bot's tasks: their list, one with its script, a run with its log, as they are after each change.
#[test]
fn an_app_reads_tasks_as_a_chats_own_tools_do() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let sessions = home.path().join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let [bot, chat] = CHATS;
    for (id, name) in [(bot, Some("Brewer")), (chat, None)] {
        let mut meta = json!({"id": id, "cwd": home.path(), "title": "Tea", "created": 1});
        if let Some(name) = name {
            meta["bot"] = json!({"name": name});
        }
        std::fs::write(sessions.join(format!("{id}.json")), meta.to_string()).unwrap();
    }
    let _daemon = serve(home, &socket);
    let mut app = open(&socket, json!({"op": "hello", "client": "baude", "here": true}));
    let mut tools = open(&socket, json!({"op": "hello", "as": bot}));
    let mut same = |asked: Value| {
        let (to_app, to_tools) = (app(asked.clone()), tools(asked.clone()));
        assert_eq!(to_app, to_tools, "{asked}");
        to_app
    };
    let list = json!({"op": "tasks", "session": bot});
    // (the first asked, by the app, before the host has opened them)
    assert_eq!(same(list.clone())["tasks"], json!([]));
    assert_eq!(same(json!({"op": "tasks", "session": chat}))["op"], "error");
    let mut act = open(&socket, json!({"op": "hello", "client": "baude", "here": true}));
    let set = |more: Value| {
        let mut task = json!({"name": "Steep", "runtime": "shell", "script": "echo Assam"});
        task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({"op": "tasks", "session": bot, "set": task})
    };
    let saved = act(set(json!({})));
    let id = saved["saved"].as_str().unwrap_or_else(|| panic!("{saved}")).to_owned();
    assert_eq!(same(list.clone())["tasks"][0]["name"], "Steep");
    let one = json!({"op": "task", "session": bot, "id": id, "script": true});
    assert_eq!(same(one.clone())["task"]["script"], "echo Assam");
    let started = act(json!({"op": "run_task", "session": bot, "id": id}));
    let run = started["run"]["id"].as_str().unwrap_or_else(|| panic!("{started}")).to_owned();
    let read = json!({"op": "task_run", "session": bot, "run": run, "pictures": true});
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while act(read.clone())["run"]["status"] != "done" {
        assert!(std::time::Instant::now() < end, "{}", act(read.clone()));
        std::thread::sleep(Duration::from_millis(100));
    }
    let shown = same(read.clone());
    assert!(shown["log"].as_array().unwrap().iter().any(|line| line["text"] == "Assam"), "{shown}");
    assert_eq!(shown["bot"], "Brewer");
    assert_eq!(same(one.clone())["runs"][0]["id"], run.as_str());
    // (changed: seen at once)
    act(set(json!({"id": id, "name": "Pour", "script": "echo Oolong"})));
    assert_eq!(same(one.clone())["task"]["script"], "echo Oolong");
    assert_eq!(same(list.clone())["tasks"][0]["name"], "Pour");
    for none in [json!({"op": "task", "session": bot, "id": "none"}), json!({"op": "task_run", "session": bot, "run": "none"})] {
        assert_eq!(same(none)["op"], "error");
    }
    // (one stopped as it goes)
    let long = act(json!({"op": "run_task", "session": bot, "script": "sleep 60", "runtime": "shell", "name": "Long"}));
    let long = json!({"op": "task_run", "session": bot, "run": long["run"]["id"]});
    assert_eq!(same(long.clone())["run"]["status"], "running");
    act(json!({"op": "task_stop", "session": bot, "run": long["run"]}));
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while act(long.clone())["run"]["status"] == "running" {
        assert!(std::time::Instant::now() < end, "not stopped");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(same(long)["run"]["status"], "stopped");
    // (its Bot renamed, so its folder's elsewhere: still read)
    let renamed = act(json!({"op": "rename", "session": bot, "title": "Potter"}));
    assert_ne!(renamed["op"], "error", "{renamed}");
    assert_eq!(same(one.clone())["task"]["script"], "echo Oolong");
    assert_eq!(same(read)["log"], shown["log"]);
    act(json!({"op": "tasks", "session": bot, "delete": id}));
    assert_eq!(same(list)["tasks"], json!([]));
    assert_eq!(same(one)["op"], "error");
}

/// A script's run ends as it's told to: at a line with a text of its stop_on, at its time limit, or by itself, all its
/// lines in its log in their order.
#[test]
fn a_run_ends_at_its_line_its_limit_or_its_end() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let sessions = home.path().join("state/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let bot = CHATS[0];
    let meta = json!({"id": bot, "cwd": home.path(), "title": "Tea", "created": 1, "bot": {"name": "Brewer"}});
    std::fs::write(sessions.join(format!("{bot}.json")), meta.to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let mut app = open(&socket, json!({"op": "hello", "client": "baude", "here": true}));
    let mut over = |script: &str, more: Value| {
        let mut task = json!({"name": "Steep", "runtime": "shell", "script": script, "notify_failure": false});
        task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let saved = app(json!({"op": "tasks", "session": bot, "set": task}));
        let started = app(json!({"op": "run_task", "session": bot, "id": saved["saved"]}));
        let began = std::time::Instant::now();
        loop {
            let shown = app(json!({"op": "task_run", "session": bot, "run": started["run"]["id"]}));
            if shown["run"]["status"] != "running" {
                return (shown, began.elapsed());
            }
            assert!(began.elapsed() < Duration::from_secs(50), "{shown}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let (done, _) = over("i=0; while [ $i -lt 300 ]; do echo $i; i=$((i+1)); done", json!({}));
    assert_eq!(done["run"]["status"], "done", "{done}");
    let lines: Vec<&str> = done["log"].as_array().unwrap().iter().filter(|line| line["kind"] == "out").map(|line| line["text"].as_str().unwrap()).collect();
    assert_eq!(lines, (0..300).map(|n| n.to_string()).collect::<Vec<_>>());
    let (stopped, took) = over("echo warm; echo it boils over; sleep 60", json!({"stop_on": ["boils"]}));
    assert_eq!(stopped["run"]["status"], "stopped", "{stopped}");
    assert_eq!((&stopped["run"]["stopped_on"]["pattern"], &stopped["run"]["stopped_on"]["line"]), (&json!("boils"), &json!("it boils over")));
    assert!(took < Duration::from_secs(20), "{took:?}");
    let (late, took) = over("sleep 60", json!({"timeout_s": 10}));
    assert_eq!(late["run"]["status"], "failed", "{late}");
    assert!(late["run"]["error"].as_str().unwrap().contains("10"), "{late}");
    assert!(took >= Duration::from_secs(9), "{took:?}");
}
