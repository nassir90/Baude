//! A chat's sign-in card is about the subscription the chat's on: it goes as the chat's moved to one that's signed in,
//! with nothing sent first, and is back if the chat's moved back (BaudeInternal#804).
use super::lost_answer::{FIRST, Lab, message};
use super::permission_mode::Head;
use serde_json::{Value, json};

const SAID: &str = "Failed to authenticate: this login reached its time limit and cannot be renewed.";

/// An account of its own beside the CLI's sign-in: its id.
pub(super) fn another(lab: &Lab) -> String {
    let token = "sk-ant-oat01-made-up";
    let done = lab.head().ask(json!({"op":"accounts","what":"add","provider":"claude","name":"Work","token":token}));
    let made = done["accounts"].as_array().unwrap_or_else(|| panic!("{done}")).iter().find(|a| a["name"] == "Work");
    made.unwrap_or_else(|| panic!("{done}"))["id"].as_str().unwrap().to_owned()
}

pub(super) fn put_on(lab: &Lab, sid: &str, account: &str) {
    let done = lab.head().ask(json!({"op":"accounts","what":"use","session":sid,"provider":"claude","id":account}));
    assert!(done["error"].is_null(), "{done}");
}

/// What a head with the chat open is told next of its sign-in.
fn told(head: &mut Head) -> Value {
    head.until(|e| e["op"] == "login_state")["login"].take()
}

/// What a head opening the chat now is told of its sign-in.
fn opened(lab: &Lab, sid: &str) -> Value {
    lab.head().ask(json!({"op":"attach","session":sid,"live":true}))["login"].take()
}

fn asks(login: &Value) {
    assert_eq!((&login["state"], &login["expired"], &login["reason"]), (&json!("needed"), &json!(true), &json!(SAID)), "{login}");
}

/// The line the agent wrote as it was told words: whether it's an account's, its process, what it was told.
pub(super) fn ran(lab: &Lab, words: &str) -> String {
    for _ in 0..200 {
        let ran = std::fs::read_to_string(lab.home.join("ran-on")).unwrap_or_default();
        if let Some(line) = ran.lines().find(|l| l.contains(words)) {
            return line.to_owned();
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("the agent never heard {words}");
}

#[test]
fn it_goes_as_the_chats_moved_to_another_subscription_and_is_back_on_the_first() {
    let lab = Lab::new();
    let work = another(&lab);
    let (mut open, mut other) = (lab.head(), lab.head());
    let sid = open.start();
    other.ask(json!({"op":"attach","session":sid,"live":true}));
    lab.head().ask(message(&sid, FIRST, "signed out"));
    asks(&told(&mut open));
    asks(&told(&mut other));
    asks(&opened(&lab, &sid));
    put_on(&lab, &sid, &work);
    assert_eq!(told(&mut open), Value::Null, "at once, nothing sent");
    assert_eq!(told(&mut other), Value::Null);
    assert_eq!(opened(&lab, &sid), Value::Null);
    put_on(&lab, &sid, "");
    asks(&told(&mut open));
    asks(&told(&mut other));
    asks(&opened(&lab, &sid));
}

/// A chat whose turn failed for want of signing in to the CLI's own, open in a head that's been told.
fn failed(lab: &Lab) -> (Head, String) {
    let mut open = lab.head();
    let sid = open.start();
    lab.head().ask(message(&sid, FIRST, "signed out"));
    asks(&told(&mut open));
    (open, sid)
}

#[test]
fn a_sign_in_going_on_is_its_subscriptions_wherever_the_chat_is_as_it_ends() {
    let lab = Lab::new();
    let work = another(&lab);
    let (mut open, sid) = failed(&lab);
    let (mut same, second) = failed(&lab);
    let (at, on) = (lab.head(), sid.clone());
    let signing = std::thread::spawn(move || {
        let mut at = at;
        at.ask(json!({"op":"login","session":on}))
    });
    assert_eq!(told(&mut open)["state"], "signing_in");
    put_on(&lab, &sid, &work);
    assert_eq!(told(&mut open), Value::Null);
    std::fs::write(lab.home.join("signed"), "").unwrap();
    assert_eq!(signing.join().unwrap()["op"], "login_end");
    assert_eq!(told(&mut same), Value::Null, "the other chat on it isn't asked any more");
    assert_eq!(opened(&lab, &second), Value::Null);
    put_on(&lab, &sid, "");
    assert_eq!(opened(&lab, &sid), Value::Null, "signed in to meanwhile");
}

#[test]
fn signing_in_to_the_clis_own_leaves_what_an_account_asks() {
    let lab = Lab::new();
    let work = another(&lab);
    let mut open = lab.head();
    let sid = open.start();
    put_on(&lab, &sid, &work);
    lab.head().ask(message(&sid, FIRST, "signed out"));
    asks(&told(&mut open));
    std::fs::write(lab.home.join("signed"), "").unwrap();
    assert_eq!(lab.head().ask(json!({"op":"login","session":sid}))["op"], "login_end");
    asks(&opened(&lab, &sid));
}

#[test]
fn it_goes_after_a_turn_that_ends_well() {
    let lab = Lab::new();
    let (mut open, sid) = failed(&lab);
    lab.head().ask(message(&sid, "aaaaaaaa-0000-4000-8000-000000000009", "and now"));
    assert_eq!(told(&mut open), Value::Null);
}

#[test]
fn it_goes_in_every_chat_on_a_subscription_thats_signed_in_to() {
    let lab = Lab::new();
    let work = another(&lab);
    let mut open = lab.head();
    let sid = open.start();
    put_on(&lab, &sid, &work);
    lab.head().ask(message(&sid, FIRST, "signed out"));
    asks(&told(&mut open));
    // (signed in to from Subscriptions, for no chat in particular)
    let done = lab.head().ask(json!({"op":"accounts","what":"token","id":work,"token":"sk-ant-oat01-another"}));
    assert!(done["error"].is_null(), "{done}");
    assert_eq!(told(&mut open), Value::Null);
    let agent = |words: &str| ran(&lab, words).split(' ').nth(1).unwrap().to_owned();
    let was = agent("signed out");
    lab.head().ask(message(&sid, "aaaaaaaa-0000-4000-8000-000000000009", "and now"));
    assert_ne!(agent("and now"), was, "its agent started again, on the new token");
}

#[test]
fn a_new_token_given_from_a_chats_card_is_said_in_it() {
    let lab = Lab::new();
    let work = another(&lab);
    let mut open = lab.head();
    let sid = open.start();
    put_on(&lab, &sid, &work);
    lab.head().ask(message(&sid, FIRST, "signed out"));
    asks(&told(&mut open));
    let token = json!({"op":"accounts","what":"token","id":work,"session":sid,"token":"sk-ant-oat01-another"});
    let done = lab.head().ask(token);
    assert!(done["error"].is_null(), "{done}");
    assert_eq!(told(&mut open)["state"], "signed_in");
    assert_eq!(opened(&lab, &sid), Value::Null, "no news to one opened later");
}

#[test]
fn a_new_token_is_used_by_a_chat_that_wasnt_refused() {
    let lab = Lab::new();
    let work = another(&lab);
    let mut open = lab.head();
    let sid = open.start();
    put_on(&lab, &sid, &work);
    lab.head().ask(message(&sid, FIRST, "two sugars"));
    open.until(|e| e["msg"]["type"] == "result");
    let done = lab.head().ask(json!({"op":"accounts","what":"token","id":work,"token":"sk-ant-oat01-another"}));
    assert!(done["error"].is_null(), "{done}");
    lab.head().ask(message(&sid, "aaaaaaaa-0000-4000-8000-000000000009", "and now"));
    let agent = |words: &str| ran(&lab, words).split(' ').nth(1).unwrap().to_owned();
    assert_ne!(agent("and now"), agent("two sugars"), "its agent started again, on the new token");
}

#[test]
fn whats_said_of_a_disabled_or_used_up_subscription_goes_and_comes_back_too() {
    let lab = Lab::with(|home| {
        std::fs::create_dir_all(home.join("state")).unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        let seen = json!({"":{"five_hour":{"percent":100.0,"resets":now + 3600.0,"seen":now}}});
        std::fs::write(home.join("state/usage_seen.json"), seen.to_string()).unwrap();
    });
    let work = another(&lab);
    let sid = lab.head().ask(json!({"op":"start","mode":"default","draft":true,"prompt":""}))["session"]["id"].as_str().unwrap().to_owned();
    let disabled = lab.head().ask(json!({"op":"accounts","what":"disable","id":"","provider":"claude","on":true}));
    assert!(disabled["error"].is_null(), "{disabled}");
    let mut open = lab.head();
    open.ask(json!({"op":"subscribe"}));
    let mut on = |account: &str, out: bool| {
        put_on(&lab, &sid, account);
        open.until(|e| {
            let mine = e["sessions"].as_array().into_iter().flatten().find(|s| s["id"] == sid.as_str());
            mine.is_some_and(|s| s["account_disabled"] == out && s["account_exhausted"] == out)
        });
    };
    on(&work, false);
    on("", true);
}
