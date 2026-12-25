//! A message its host took, its answer lost on the way (the connection gone first), sent again by the same id: taken
//! once, however it was sent (BaudeInternal#743).
use super::permission_mode::Head;
use super::serve;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

/// An agent that writes down each message it's given. A turn told to wait ends once the file `go` is there.
const AGENT: &str = r#"#!/bin/sh
if [ "$1 $2" = "auth login" ]; then
    i=0; while [ ! -f "$HOME/signed" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done
    exit 0
fi
[ "$1" = auth ] && exit 1
while IFS= read -r line; do
    case "$line" in
      *'"type":"control_request"'*)
        id=$(echo "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
        printf '{"type":"control_response","response":{"request_id":"%s","subtype":"success","response":{}}}\n' "$id" ;;
      *'"type":"user"'*)
        echo "$line" >> "$HOME/heard"
        echo "${CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR:+account} $$ $line" >> "$HOME/ran-on"
        case "$line" in *'ask me'*) echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","tool_use_id":"t1","input":{"questions":[{"question":"Which milk?","options":[{"label":"Oat"},{"label":"Soy"}]}]}}}'; continue ;; esac
        case "$line" in *'signed out'*) echo '{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: this login reached its time limit and cannot be renewed. Run claude auth login."}'; continue ;; esac
        case "$line" in *'wait here'*) i=0; while [ ! -f "$HOME/go" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done ;; esac
        case "$line" in *'at the limit'*) echo '{"type":"rate_limit_event","rate_limit_info":{"rateLimitType":"five_hour","status":"rejected","utilization":1.0,"resetsAt":4102444800}}' ;; esac
        echo '{"type":"result","subtype":"success","result":"ok"}' ;;
    esac
done
"#;

pub(super) const FIRST: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const SECOND: &str = "aaaaaaaa-0000-4000-8000-000000000002";

pub(super) struct Lab {
    pub(super) home: PathBuf,
    pub(super) socket: PathBuf,
    _daemon: super::Daemon,
}

impl Lab {
    pub(super) fn new() -> Self {
        Self::with(|_| ())
    }

    /// One whose folder is as `set` leaves it before its host starts.
    pub(super) fn with(set: impl FnOnce(&std::path::Path)) -> Self {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        set(home.path());
        let cli = home.path().join("claude");
        fs::write(&cli, AGENT).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let (at, socket) = (home.path().to_owned(), home.path().join("run/host.sock"));
        Self { home: at, _daemon: serve(home, &socket), socket }
    }

    pub(super) fn head(&self) -> Head {
        Head::new(&self.socket, None)
    }

    pub(super) fn restart(&mut self) {
        self._daemon.restart(&self.socket);
    }

    /// Its host told to stop, as an update does, and started again.
    pub(super) fn restart_kindly(&mut self) {
        let host = self._daemon.child.id().to_string();
        assert!(std::process::Command::new("/bin/kill").arg(host).status().unwrap().success());
        self._daemon.child.wait().unwrap();
        self._daemon.restart(&self.socket);
    }

    /// Its host ended, its folder changed, and it started again.
    pub(super) fn restart_with(&mut self, change: impl FnOnce(&std::path::Path)) {
        self._daemon.child.kill().unwrap();
        self._daemon.child.wait().unwrap();
        change(&self.home);
        self._daemon.restart(&self.socket);
    }

    /// How many times the agent was told words, once it has had time to be told again.
    pub(super) fn told(&self, words: &str) -> usize {
        std::thread::sleep(Duration::from_millis(700));
        fs::read_to_string(self.home.join("heard")).unwrap_or_default().matches(words).count()
    }
}

pub(super) fn message(sid: &str, id: &str, words: &str) -> Value {
    json!({"op":"input","session":sid,"msg":{"type":"user","uuid":id,"message":{"role":"user","content":words}}})
}

pub(super) fn queued(sid: &str, id: &str, words: &str) -> Value {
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
fn a_queued_message_deleted_elsewhere_stays_deleted_when_its_sent_again_late() {
    let lab = Lab::new();
    let sid = lab.head().start();
    assert_eq!(lab.head().ask(message(&sid, SECOND, "wait here"))["op"], "accepted");
    lab.head().hang_up_after(queued(&sid, FIRST, "buy milk"));
    std::thread::sleep(Duration::from_millis(300));
    let mut phone = lab.head();
    let left = phone.ask(json!({"op":"queue","session":sid,"drop":[FIRST]}));
    assert_eq!(left["queue"]["turns"].as_array().unwrap().len(), 0, "{left}");
    let again = lab.head().ask(queued(&sid, FIRST, "buy milk"));
    assert_eq!(again["queue"]["turns"].as_array().unwrap().len(), 0, "{again}");
    // (taken out to be sent now, as the phone does: sent)
    let third = "aaaaaaaa-0000-4000-8000-000000000003";
    phone.ask(queued(&sid, third, "and bread"));
    phone.ask(json!({"op":"queue","session":sid,"drop":[third]}));
    assert_eq!(phone.ask(message(&sid, third, "and bread"))["op"], "accepted");
    fs::write(lab.home.join("go"), "").unwrap();
    assert_eq!(lab.told("buy milk"), 0);
    assert_eq!(lab.told("and bread"), 1);
}

#[test]
fn a_reply_whose_answer_was_lost_is_taken_once() {
    let lab = Lab::new();
    let sid = lab.head().start();
    let mut head = lab.head();
    let raised = Head::new(&lab.socket, Some(&sid)).ask(json!({"op":"inbox_raise","session":sid,"body":"Which milk?","buttons":[{"label":"Oat"}]}));
    let reply = json!({"op":"inbox_say","ask":raised["ask"],"text":"the oat one","id":FIRST});
    lab.head().hang_up_after(reply.clone());
    std::thread::sleep(Duration::from_millis(300));
    let again = head.ask(reply);
    assert_ne!(again["op"], "error", "{again}");
    assert_eq!(lab.told("the oat one"), 1);
}

#[test]
fn a_model_question_answered_whose_answer_was_lost_isnt_refused_after() {
    // (answered, it's no longer waiting: sent again, it's the reply that was taken, not one too late)
    let lab = Lab::new();
    let sid = lab.head().start();
    let mut head = lab.head();
    head.ask(message(&sid, SECOND, "ask me"));
    let ask = (0..50).find_map(|_| {
        std::thread::sleep(Duration::from_millis(100));
        Some(head.ask(json!({"op":"inbox"}))["asks"][0]["id"].clone()).filter(|id| id.is_string())
    }).expect("its question, in the Inbox");
    let reply = |id: &str| json!({"op":"inbox_say","ask":ask,"text":"the oat one","id":id});
    lab.head().hang_up_after(reply(FIRST));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(head.ask(reply(FIRST))["op"], "inbox_done");
    assert_eq!(head.ask(reply(SECOND))["op"], "error", "a new one is too late");
}

#[test]
fn a_chat_whose_started_was_lost_is_started_once() {
    let lab = Lab::new();
    let start = |key: &str| json!({"op":"start","mode":"default","prompt":"buy milk","start_key":key});
    lab.head().hang_up_after(start(FIRST));
    assert_eq!(lab.told("buy milk"), 1);
    let mut head = lab.head();
    let again = head.ask(start(FIRST));
    assert_eq!(again["session"]["start_key"], FIRST, "{again}");
    assert_eq!(lab.told("buy milk"), 1);
    let other = head.ask(start(SECOND));
    assert_ne!(other["session"]["id"], again["session"]["id"]);
    assert_eq!(lab.told("buy milk"), 2);
}
