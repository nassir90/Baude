//! A message its host took, its answer lost on the way (the connection gone first), sent again by the same id: taken
//! once, however it was sent (BaudeInternal#743).
use super::permission_mode::Head;
use super::serve;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

/// An agent that writes down each message it's given. A turn told to wait ends once the file `go` is there.
const AGENT: &str = r#"#!/bin/sh
while IFS= read -r line; do
    case "$line" in
      *'"type":"control_request"'*)
        id=$(echo "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
        printf '{"type":"control_response","response":{"request_id":"%s","subtype":"success","response":{}}}\n' "$id" ;;
      *'"type":"user"'*)
        echo "$line" >> "$HOME/heard"
        case "$line" in *'wait here'*) i=0; while [ ! -f "$HOME/go" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done ;; esac
        echo '{"type":"result","subtype":"success","result":"ok"}' ;;
    esac
done
"#;

const FIRST: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const SECOND: &str = "aaaaaaaa-0000-4000-8000-000000000002";

struct Lab {
    home: PathBuf,
    socket: PathBuf,
    _daemon: super::Daemon,
}

impl Lab {
    fn new() -> Self {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let cli = home.path().join("claude");
        fs::write(&cli, AGENT).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let (at, socket) = (home.path().to_owned(), home.path().join("run/host.sock"));
        Self { home: at, _daemon: serve(home, &socket), socket }
    }

    fn head(&self) -> Head {
        Head::new(&self.socket, None)
    }

    /// How many times the agent was told words, once it has had time to be told again.
    fn told(&self, words: &str) -> usize {
        std::thread::sleep(Duration::from_millis(700));
        fs::read_to_string(self.home.join("heard")).unwrap_or_default().matches(words).count()
    }
}

fn message(sid: &str, id: &str, words: &str) -> Value {
    json!({"op":"input","session":sid,"msg":{"type":"user","uuid":id,"message":{"role":"user","content":words}}})
}

fn queued(sid: &str, id: &str, words: &str) -> Value {
    json!({"op":"queue","session":sid,"add":[{"id":id,"text":words,"content":words}]})
}

#[test]
fn a_message_whose_answer_was_lost_is_taken_once() {
    let lab = Lab::new();
    let sid = lab.head().start();
    lab.head().hang_up_after(message(&sid, FIRST, "buy milk"));
    assert_eq!(lab.told("buy milk"), 1, "taken, though nobody read the answer");
    assert_eq!(lab.head().ask(message(&sid, FIRST, "buy milk"))["op"], "accepted");
    assert_eq!(lab.told("buy milk"), 1);
    // (what a head did that sent it as a new message: the agent told twice)
    assert_eq!(lab.head().ask(message(&sid, SECOND, "buy milk"))["op"], "accepted");
    assert_eq!(lab.told("buy milk"), 2);
}

#[test]
fn a_queued_message_whose_answer_was_lost_is_taken_once() {
    let lab = Lab::new();
    let sid = lab.head().start();
    assert_eq!(lab.head().ask(message(&sid, SECOND, "wait here"))["op"], "accepted");
    lab.head().hang_up_after(queued(&sid, FIRST, "buy milk"));
    // (still waiting: the same one)
    let mut head = lab.head();
    let again = head.ask(queued(&sid, FIRST, "buy milk"));
    assert_eq!(again["queue"]["turns"].as_array().unwrap().len(), 1, "{again}");
    fs::write(lab.home.join("go"), "").unwrap();
    assert_eq!(lab.told("buy milk"), 1);
    // (gone to the agent by the time it's sent again, and another waiting with it: joined with that, it went twice)
    fs::remove_file(lab.home.join("go")).unwrap();
    assert_eq!(head.ask(message(&sid, "aaaaaaaa-0000-4000-8000-000000000003", "wait here"))["op"], "accepted");
    head.ask(queued(&sid, "aaaaaaaa-0000-4000-8000-000000000004", "and bread"));
    let again = head.ask(queued(&sid, FIRST, "buy milk"));
    fs::write(lab.home.join("go"), "").unwrap();
    assert_eq!(lab.told("and bread"), 1);
    assert_eq!(lab.told("buy milk"), 1, "{again}");
}

#[test]
fn a_message_still_queued_and_sent_again_as_an_ordinary_one_is_taken_once() {
    let lab = Lab::new();
    let sid = lab.head().start();
    assert_eq!(lab.head().ask(message(&sid, SECOND, "wait here"))["op"], "accepted");
    lab.head().hang_up_after(queued(&sid, FIRST, "buy milk"));
    std::thread::sleep(Duration::from_millis(300));
    let mut head = lab.head();
    head.ask(queued(&sid, "aaaaaaaa-0000-4000-8000-000000000004", "and bread"));
    assert_eq!(head.ask(message(&sid, FIRST, "buy milk"))["op"], "accepted");
    fs::write(lab.home.join("go"), "").unwrap();
    assert_eq!(lab.told("and bread"), 1);
    assert_eq!(lab.told("buy milk"), 1);
}

#[test]
fn a_reply_whose_answer_was_lost_is_taken_once() {
    let lab = Lab::new();
    let sid = lab.head().start();
    let mut head = lab.head();
    let raised = head.ask(json!({"op":"inbox_raise","session":sid,"body":"Which milk?","buttons":[{"label":"Oat"}]}));
    let reply = json!({"op":"inbox_say","ask":raised["ask"]["id"],"text":"the oat one","id":FIRST});
    lab.head().hang_up_after(reply.clone());
    std::thread::sleep(Duration::from_millis(300));
    let again = head.ask(reply);
    assert_ne!(again["op"], "error", "{again}");
    assert_eq!(lab.told("the oat one"), 1);
}
