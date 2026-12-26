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

    /// The answer of the chat of this title sent the one that asked it, as a message from it.
    fn answered(&self, title: &str) {
        self.soon("the answer", || {
            let heard = fs::read_to_string(self.home.join("heard")).unwrap_or_default();
            heard.split_once(&format!("“{title}” on test")).is_some_and(|(_, said)| said.contains("ok"))
        });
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
    lab.answered("Hinges");
}

/// A task's question to its Bot, which the host sends: in the Bot's queue till its subscription is back.
#[test]
fn a_tasks_question_waits_for_its_bots_subscription() {
    let lab = Lab::new();
    let bot = lab.started("hello");
    let made = lab.head().ask(json!({"op":"bot","session":bot,"bot":{"name":"Juniper"}}));
    assert_ne!(made["op"], "error", "{made}");
    assert_eq!(lab.told_within("hello", 30), 1);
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

/// A chat a restart cut short, asked something while its subscription is out: asked it once, however long it waits.
#[test]
fn a_chat_cut_short_is_asked_once() {
    let mut lab = Lab::new();
    let (asker, asked) = (lab.started("hello"), lab.started("wait here"));
    lab.soon("at its turn", || fs::read_to_string(lab.home.join("heard")).unwrap_or_default().contains("wait here"));
    lab.restart_kindly();
    assert!(lab.kept(&asked).unwrap()["cut"].is_number(), "its turn cut short");
    lab.disable(true);
    let (said, _) = lab.tool(&asker, "message_chat", json!({"session":asked,"text":"Sweep the porch"}));
    assert!(said["waiting"].is_string(), "{said}");
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(lab.queue(&asked).len(), 1);
    assert_eq!(lab.kept(&asker).unwrap()["waits_on"].as_array().unwrap().len(), 1);
    lab.disable(false);
    assert_eq!(lab.told_within("Sweep the porch", 30), 1);
    lab.answered("wait here");
}

/// Its agent stopped as the subscription is disabled while the message waits: the answer still comes.
#[test]
fn a_waiting_chats_answer_comes_though_its_agent_was_stopped() {
    let lab = Lab::new();
    let (asker, asked) = (lab.started("hello"), lab.started("Plant the bulbs"));
    lab.soon("its first turn", || fs::read_to_string(lab.home.join("heard")).unwrap_or_default().contains("Plant the bulbs"));
    lab.use_up();
    lab.soon("used up", || {
        let listed = lab.head().ask(json!({"op":"attach","session":asked}));
        listed["session"]["account_exhausted"] == true
    });
    let (said, _) = lab.tool(&asker, "message_chat", json!({"session":asked,"text":"And water them"}));
    assert!(said["waiting"].as_str().is_some_and(|w| w.contains("used up until")), "{said}");
    std::thread::sleep(Duration::from_secs(1));
    lab.disable(true);
    std::thread::sleep(Duration::from_secs(2));
    lab.resets();
    lab.disable(false);
    assert_eq!(lab.told_within("And water them", 90), 1);
    lab.answered("Plant the bulbs");
}

/// A Bot's finished chat with a message waiting isn't archived, which would drop it.
#[test]
fn a_finished_chat_with_a_message_waiting_isnt_archived() {
    let mut lab = Lab::new();
    let bot = lab.started("hello");
    lab.head().ask(json!({"op":"bot","session":bot,"bot":{"name":"Juniper"}}));
    lab.disable(true);
    let started = lab.start(json!({"prompt":"Stack the chairs","spawned_by":bot}));
    let sid = started["session"]["id"].as_str().unwrap().to_owned();
    lab.restart_with(|home| {
        let path = home.join(format!("state/sessions/{sid}.json"));
        let mut kept: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        kept["bot_child_done"] = json!(true);
        kept["bot_child_archive_at"] = json!(1.0);
        fs::write(path, kept.to_string()).unwrap();
    });
    lab.soon("its archive clock off", || lab.kept(&sid).unwrap()["bot_child_archive_at"].is_null());
    assert_ne!(lab.kept(&sid).unwrap()["archived"], true);
    lab.disable(false);
    assert_eq!(lab.told_within("Stack the chairs", 30), 1);
}

/// Who a message is from is the host's to say, never the head's that sends it.
#[test]
fn a_head_cant_name_another_sender() {
    let lab = Lab::new();
    let sid = lab.started("hello");
    lab.disable(true);
    let mut sent = super::lost_answer::message(&sid, super::lost_answer::FIRST, "Feed the cat");
    sent["_sender"] = json!({"kind":"bot","name":"Someone else"});
    assert_eq!(lab.head().ask(sent)["op"], "accepted");
    lab.start(json!({"prompt":"Feed the dog","_sender":{"kind":"bot","name":"Someone else"}}));
    lab.disable(false);
    assert_eq!(lab.told_within("Feed the cat", 30), 1);
    assert_eq!(lab.told_within("Feed the dog", 30), 1);
    assert_eq!(lab.told("Someone else"), 0);
}

/// Tasks of one Bot that ask it at once: one at a time, each run done with its own answer, and one stopped as it waits
/// for a busy Bot over at once, its question out of the queue.
#[test]
fn a_bots_tasks_ask_it_one_at_a_time_and_a_stopped_one_waits_no_more() {
    let lab = Lab::new();
    let bot = lab.started("hello");
    lab.head().ask(json!({"op":"bot","session":bot,"bot":{"name":"Juniper"}}));
    let ask = |script: &str| {
        let run = lab.head().ask(json!({"op":"run_task","session":bot,"script":script,"runtime":"bot","name":"Parcels"}));
        run["run"]["id"].as_str().unwrap_or_else(|| panic!("{run}")).to_owned()
    };
    let shown = |run: &str| lab.head().ask(json!({"op":"task_run","session":bot,"run":run}));
    let runs = [ask("Weigh the parcels"), ask("Stamp the parcels")];
    for run in &runs {
        lab.soon("answered", || shown(run)["run"]["status"] == "done");
        let log = shown(run)["log"].clone();
        let kinds: Vec<&str> = log.as_array().unwrap().iter().map(|line| line["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["ask", "answer"], "{log}");
    }
    assert_eq!((lab.told("Weigh the parcels"), lab.told("Stamp the parcels")), (1, 1));
    lab.head().ask(json!({"op":"input","session":bot,"msg":{"type":"user","uuid":"00000000-0000-4000-8000-00000000000a","message":{"role":"user","content":"wait here"}}}));
    lab.soon("at a turn", || fs::read_to_string(lab.home.join("heard")).unwrap_or_default().contains("wait here"));
    let run = ask("Post the parcels");
    lab.soon("in the queue", || lab.queue(&bot).len() == 1);
    assert_eq!(shown(&run)["run"]["status"], "asking");
    lab.head().ask(json!({"op":"task_stop","session":bot,"run":run}));
    lab.soon("stopped", || shown(&run)["run"]["status"] == "stopped");
    assert_eq!(lab.queue(&bot).len(), 0);
    assert_eq!(lab.told("Post the parcels"), 0);
}
