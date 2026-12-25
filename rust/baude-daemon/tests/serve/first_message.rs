//! A new chat's first message while its subscription is out: kept as a written-in chat's is, never lost with the
//! empty chat it was sent in (BaudeInternal#787).
use super::lost_answer::{FIRST, Lab, message, queued};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
}

/// The subscription's five hours used up till resets.
fn use_up(home: &Path, resets: f64) {
    let seen = json!({"":{"five_hour":{"percent":100.0,"resets":resets,"seen":now()}}});
    fs::write(home.join("state/usage_seen.json"), seen.to_string()).unwrap();
}

impl Lab {
    pub(super) fn used_up() -> Self {
        Self::with(|home| {
            fs::create_dir_all(home.join("state")).unwrap();
            use_up(home, now() + 3600.0);
        })
    }

    pub(super) fn use_up(&self) {
        use_up(&self.home, now() + 3600.0);
    }

    /// Its limit reset, a second from now.
    pub(super) fn resets(&self) {
        use_up(&self.home, now() + 1.0);
    }

    /// A new session as a head opens one: nothing said in it yet.
    fn unwritten(&self) -> String {
        let started = self.head().ask(json!({"op":"start","mode":"default","draft":true,"prompt":""}));
        assert_eq!(started["session"]["draft"], true, "{started}");
        started["session"]["id"].as_str().unwrap().to_owned()
    }

    pub(super) fn disable(&self, on: bool) {
        let done = self.head().ask(json!({"op":"accounts","what":"disable","id":"","provider":"claude","on":on}));
        assert_ne!(done["op"], "error", "{done}");
    }

    /// The chat as it's kept on disk, which is all a host has of it after a restart.
    pub(super) fn kept(&self, sid: &str) -> Option<Value> {
        serde_json::from_slice(&fs::read(self.home.join(format!("state/sessions/{sid}.json"))).ok()?).ok()
    }

    /// The first message, waiting: the chat listed as one written in, titled by it, and kept on disk with it.
    pub(super) fn waits(&self, sid: &str, words: &str) {
        let open = self.head().ask(json!({"op":"attach","session":sid,"live":true}));
        assert_eq!(open["queue"]["turns"][0]["text"], words, "{open}");
        assert_eq!(open["queue"]["turns"].as_array().unwrap().len(), 1, "{open}");
        assert_ne!(open["session"]["draft"], true, "{open}");
        assert_eq!(open["session"]["title"], words, "{open}");
        let kept = self.kept(sid).expect("kept on disk");
        assert_eq!(kept["queue"]["turns"][0]["text"], words, "{kept}");
        assert_eq!(kept["queue_paused"], true, "{kept}");
        assert_eq!(self.told(words), 0, "not sent while its subscription is out");
    }

    pub(super) fn told_within(&self, words: &str, secs: u64) -> usize {
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        while std::time::Instant::now() < end && !fs::read_to_string(self.home.join("heard")).unwrap_or_default().contains(words) {
            std::thread::sleep(Duration::from_millis(100));
        }
        self.told(words)
    }
}

#[test]
fn a_new_chats_first_message_waits_for_a_disabled_subscription() {
    let mut lab = Lab::new();
    let sid = lab.unwritten();
    assert!(lab.kept(&sid).is_none(), "nothing said in it: not kept");
    lab.disable(true);
    let sent = lab.head().ask(message(&sid, FIRST, "Order twelve batteries"));
    assert_eq!(sent["op"], "accepted", "{sent}");
    lab.waits(&sid, "Order twelve batteries");
    lab.restart();
    lab.waits(&sid, "Order twelve batteries");
    lab.disable(false);
    assert_eq!(lab.told_within("Order twelve batteries", 30), 1, "sent once, as it's enabled again");
    assert_eq!(lab.kept(&sid).unwrap()["queue"]["turns"], json!([]));
}

#[test]
fn a_new_chats_first_message_waits_for_a_used_up_subscription() {
    let lab = Lab::used_up();
    let sid = lab.unwritten();
    let sent = lab.head().ask(message(&sid, FIRST, "Read the clocks"));
    assert_eq!(sent["op"], "accepted", "{sent}");
    lab.waits(&sid, "Read the clocks");
    lab.resets();
    assert_eq!(lab.told_within("Read the clocks", 90), 1, "sent once, as its limit resets");
}

#[test]
fn a_message_queued_in_a_new_chat_is_kept_too() {
    let lab = Lab::new();
    let sid = lab.unwritten();
    lab.disable(true);
    let sent = lab.head().ask(queued(&sid, FIRST, "Water the ferns"));
    assert_eq!(sent["op"], "queue", "{sent}");
    lab.waits(&sid, "Water the ferns");
    lab.disable(false);
    assert_eq!(lab.told_within("Water the ferns", 30), 1, "sent once, as it's enabled again");
}

#[test]
fn a_bot_made_of_a_new_chat_is_kept_before_its_written_in() {
    let lab = Lab::new();
    let sid = lab.unwritten();
    let made = lab.head().ask(json!({"op":"bot","session":sid,"bot":{"name":"Juniper"}}));
    assert_ne!(made["op"], "error", "{made}");
    assert_eq!(lab.kept(&sid).expect("kept on disk")["bot"]["name"], "Juniper");
    lab.disable(true);
    let sent = lab.head().ask(message(&sid, FIRST, "Sort the seeds"));
    assert_eq!(sent["op"], "accepted", "{sent}");
    let kept = lab.kept(&sid).unwrap();
    assert_eq!(kept["queue"]["turns"][0]["text"], "Sort the seeds", "{kept}");
    assert_eq!(kept["bot_child_reused"], true, "{kept}");
}
