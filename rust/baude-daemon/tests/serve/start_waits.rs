//! A chat started with its first message while its subscription is out: the message waits as one sent in an open chat
//! does, however the chat's started, and whoever asked for it is told; what the host itself has for a chat waits too
//! (BaudeInternal#793).
use super::lost_answer::Lab;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

impl Lab {
    fn start(&self, given: Value) -> Value {
        let mut start = json!({"op":"start","mode":"default"});
        start.as_object_mut().unwrap().extend(given.as_object().unwrap().clone());
        self.head().ask(start)
    }

    fn started(&self, words: &str) -> String {
        let started = self.start(json!({"prompt": words}));
        assert_eq!(started["op"], "started", "{started}");
        started["session"]["id"].as_str().unwrap().to_owned()
    }

    /// A mesh tool called as the chat sid's agent calls it: what it's told, and how long it took.
    fn tool(&self, sid: &str, name: &str, given: Value) -> (Value, Duration) {
        let mut tools = Command::new(env!("CARGO_BIN_EXE_baude-daemon"))
            .arg("mesh-tools")
            .env("HOME", &self.home)
            .env("XDG_STATE_HOME", self.home.join("state-home"))
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("BAUDE_RUNTIME_DIR", self.home.join("run"))
            .env("BAUDE_SOCKET", &self.socket)
            .env("BAUDE_SESSION", sid)
            .env_remove("BAUDE_BOT_OF")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut to = tools.stdin.take().unwrap();
        let mut from = BufReader::new(tools.stdout.take().unwrap());
        let mut call = |id: u64, method: &str, params: Value| -> Value {
            writeln!(to, "{}", json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).unwrap();
            loop {
                let mut line = String::new();
                assert_ne!(from.read_line(&mut line).unwrap(), 0, "{method}: no answer");
                let said: Value = serde_json::from_str(&line).unwrap();
                if said["id"] == id {
                    return said;
                }
            }
        };
        call(1, "initialize", json!({"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}));
        let began = Instant::now();
        let said = call(2, "tools/call", json!({"name":name,"arguments":given}));
        let took = began.elapsed();
        drop(to);
        let _ = tools.kill();
        let _ = tools.wait();
        let text = said["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{said}"));
        (serde_json::from_str(text).unwrap_or_else(|_| json!(text)), took)
    }

    fn queue(&self, sid: &str) -> Vec<Value> {
        let open = self.head().ask(json!({"op":"attach","session":sid,"live":true}));
        open["queue"]["turns"].as_array().cloned().unwrap_or_default()
    }

    fn soon(&self, what: &str, is: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !is() {
            assert!(Instant::now() < end, "{what}: {}", fs::read_to_string(self.home.join("heard")).unwrap_or_default());
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn a_chat_started_with_its_message_waits_for_a_disabled_subscription() {
    let mut lab = Lab::new();
    lab.disable(true);
    let sid = lab.started("Count the jars");
    lab.waits(&sid, "Count the jars");
    lab.restart();
    lab.waits(&sid, "Count the jars");
    lab.disable(false);
    assert_eq!(lab.told_within("Count the jars", 30), 1, "sent once, as it's enabled again");
    assert!(lab.queue(&sid).is_empty());
}

#[test]
fn a_chat_started_with_its_message_waits_for_a_used_up_subscription() {
    let lab = Lab::used_up();
    let sid = lab.started("Wind the clocks");
    lab.waits(&sid, "Wind the clocks");
    lab.resets();
    assert_eq!(lab.told_within("Wind the clocks", 90), 1, "sent once, as its limit resets");
}

/// The answer lost on the way, the start sent again: one chat, its message in it once.
#[test]
fn a_waiting_start_sent_again_is_the_same_chat() {
    let lab = Lab::new();
    lab.disable(true);
    let start = json!({"prompt":"Label the boxes","start_key":"aaaaaaaa-0000-4000-8000-00000000000a"});
    let (first, again) = (lab.start(start.clone()), lab.start(start));
    assert_eq!(first["session"]["id"], again["session"]["id"], "{again}");
    lab.waits(first["session"]["id"].as_str().unwrap(), "Label the boxes");
}

/// One that isn't kept may be gone before its subscription is back: refused, saying why.
#[test]
fn a_chat_thats_not_kept_isnt_started_on_a_disabled_subscription() {
    let lab = Lab::new();
    lab.disable(true);
    let refused = lab.start(json!({"ephemeral":true,"prompt":"What's a gnomon?"}));
    assert_eq!(refused["op"], "error", "{refused}");
    assert!(refused["detail"].as_str().or(refused["error"].as_str()).unwrap().contains("is disabled"), "{refused}");
    assert_eq!(lab.told("gnomon"), 0);
}

#[test]
fn a_chat_that_starts_or_messages_one_is_told_at_once_that_it_waits() {
    let lab = Lab::new();
    let asker = lab.started("hello");
    lab.disable(true);
    let (said, took) = lab.tool(&asker, "start_session", json!({"prompt":"Oil the hinges","title":"Hinges","timeout_s":60}));
    assert!(took < Duration::from_secs(20), "not waited on: {took:?}");
    let waiting = said["waiting"].as_str().unwrap_or_else(|| panic!("{said}"));
    assert!(waiting.contains("disabled") && waiting.contains("comes to you as a message"), "{waiting}");
    assert_eq!(said["notify"], true, "{said}");
    let sid = said["session"].as_str().unwrap().to_owned();
    assert_eq!(lab.queue(&sid)[0]["text"], "Oil the hinges");
    // (messaged as it waits: behind it, and said so too)
    let (more, _) = lab.tool(&asker, "message_chat", json!({"session":sid,"text":"And the gate","wait":false,"notify":false}));
    assert!(more["waiting"].as_str().is_some_and(|w| !w.contains("comes to you")), "{more}");
    assert_eq!(more["notify"], Value::Null, "{more}");
    assert_eq!(lab.queue(&sid).len(), 2);
    assert_eq!(lab.told("Oil the hinges"), 0);
    lab.disable(false);
    assert_eq!(lab.told_within("Oil the hinges", 30), 1);
    // (its answer sent the chat that asked, as a message from it)
    lab.soon("the answer", || {
        let heard = fs::read_to_string(lab.home.join("heard")).unwrap_or_default();
        heard.split_once("from subagent “Hinges”").is_some_and(|(_, said)| said.contains("ok"))
    });
}

/// A task's question to its Bot, which the host sends: in the Bot's queue till its subscription is back.
#[test]
fn a_tasks_question_waits_for_its_bots_subscription() {
    let lab = Lab::new();
    let bot = lab.started("hello");
    let made = lab.head().ask(json!({"op":"bot","session":bot,"bot":{"name":"Juniper"}}));
    assert_ne!(made["op"], "error", "{made}");
    assert_eq!(lab.told("hello"), 1);
    lab.disable(true);
    let run = lab.head().ask(json!({"op":"run_task","session":bot,"script":"Weigh the parcels","runtime":"bot","name":"Parcels"}));
    assert_ne!(run["op"], "error", "{run}");
    lab.soon("in the queue", || lab.queue(&bot).len() == 1);
    let queued = lab.queue(&bot);
    assert!(queued[0]["text"].as_str().unwrap().contains("Weigh the parcels"), "{queued:?}");
    assert_eq!(queued[0]["sender"]["kind"], "host", "{queued:?}");
    assert_eq!(lab.told("Weigh the parcels"), 0);
    lab.disable(false);
    assert_eq!(lab.told_within("Weigh the parcels", 30), 1);
}
