//! A subscription picked for a chat while a turn's going: its next message is the new one's, and what the turn says of its
//! limits is the old one's (BaudeInternal#822).
use super::lost_answer::{FIRST, Lab, message, queued};
use super::permission_mode::Head;
use super::sign_in_card::{another, put_on};
use serde_json::{Value, json};
use std::{fs, time::Duration};

const SECOND: &str = "aaaaaaaa-0000-4000-8000-000000000002";

/// Whether the agent told words ran on the account (else the CLI's own sign-in), once it's been told them.
fn on_account(lab: &Lab, words: &str) -> bool {
    for _ in 0..200 {
        let ran = fs::read_to_string(lab.home.join("ran-on")).unwrap_or_default();
        if let Some(line) = ran.lines().find(|l| l.contains(words)) {
            return line.starts_with("account ");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the agent never heard {words}");
}

/// A chat in a turn that goes on till `go` is there.
fn at_work(lab: &Lab, words: &str) -> (Head, String) {
    let mut open = lab.head();
    let sid = open.start();
    lab.head().ask(message(&sid, FIRST, words));
    assert!(!on_account(lab, words));
    (open, sid)
}

fn over(lab: &Lab, open: &mut Head) {
    fs::write(lab.home.join("go"), "").unwrap();
    open.until(|e| e["msg"]["type"] == "result");
}

fn listed(lab: &Lab, sid: &str) -> Value {
    lab.head().ask(json!({"op":"attach","session":sid,"live":true}))["session"].take()
}

#[test]
fn the_next_message_is_the_picked_accounts() {
    let lab = Lab::new();
    let work = another(&lab);
    let (mut open, sid) = at_work(&lab, "wait here");
    put_on(&lab, &sid, &work);
    assert_eq!(listed(&lab, &sid)["account"]["id"], work.as_str());
    over(&lab, &mut open);
    lab.head().ask(message(&sid, SECOND, "and the lids"));
    assert!(on_account(&lab, "and the lids"));
}

#[test]
fn a_queued_message_goes_on_the_picked_account() {
    let lab = Lab::new();
    let work = another(&lab);
    let (mut open, sid) = at_work(&lab, "wait here");
    lab.head().ask(queued(&sid, SECOND, "and the lids"));
    put_on(&lab, &sid, &work);
    over(&lab, &mut open);
    assert!(on_account(&lab, "and the lids"));
}

#[test]
fn one_picked_back_changes_nothing() {
    let lab = Lab::new();
    let work = another(&lab);
    let (mut open, sid) = at_work(&lab, "wait here");
    put_on(&lab, &sid, &work);
    put_on(&lab, &sid, "");
    over(&lab, &mut open);
    lab.head().ask(message(&sid, SECOND, "and the lids"));
    assert!(!on_account(&lab, "and the lids"));
}

#[test]
fn a_restart_of_its_host_keeps_the_pick() {
    let mut lab = Lab::new();
    let work = another(&lab);
    let (_, sid) = at_work(&lab, "wait here");
    put_on(&lab, &sid, &work);
    lab.restart();
    assert_eq!(listed(&lab, &sid)["account"]["id"], work.as_str());
    lab.head().ask(message(&sid, SECOND, "and the lids"));
    assert!(on_account(&lab, "and the lids"));
}

#[test]
fn a_limit_the_turn_meets_is_the_old_ones() {
    let lab = Lab::new();
    let work = another(&lab);
    let (mut open, sid) = at_work(&lab, "wait here, at the limit");
    put_on(&lab, &sid, &work);
    over(&lab, &mut open);
    assert_eq!(listed(&lab, &sid)["account_exhausted"], false, "the one picked isn't used up");
    lab.head().ask(message(&sid, SECOND, "and the lids"));
    assert!(on_account(&lab, "and the lids"));
    put_on(&lab, &sid, "");
    assert_eq!(listed(&lab, &sid)["account_exhausted"], true, "the one it ran on is");
}
