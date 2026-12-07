//! What the app tells this machine's host for Telemetry while it collects (telemetryview.Recorder): its process
//! (hello, so the host samples it), and each chat event as it happens, timestamped — a chat opened in a window, the
//! chat in front (someone at the machine), left, a turn sent — queued while the host isn't there.

use serde_json::{Value, json};

pub const QUEUE_MAX: usize = 1000;

/// A chat as events name it: (its host's id, its id).
pub type Chat = (String, String);

#[derive(Default)]
pub struct Recorder {
    pub app: String,
    pub on: bool,
    host_pid: Option<i64>,
    opened: Vec<Chat>,
    front: Option<Chat>,
    queue: Vec<Value>,
}

impl Recorder {
    pub fn new(app: &str) -> Self {
        Self {
            app: app.to_owned(),
            ..Default::default()
        }
    }

    /// The host's info heard: whether it collects, its pid. Returns whether to say hello (switched on, or a host
    /// started again).
    pub fn heard(&mut self, on: bool, pid: Option<i64>) -> bool {
        let mut hello = false;
        if on != self.on {
            self.on = on;
            if on {
                hello = true;
            } else {
                self.queue.clear();
                self.opened.clear();
                self.front = None;
            }
        } else if on && pid != self.host_pid {
            hello = true;
            self.front = None;
        }
        self.host_pid = pid;
        hello
    }

    fn event(&mut self, kind: &str, chat: &Chat) {
        let at = (crate::when::now() * 1000.0).round() / 1000.0;
        self.queue
            .push(json!({"at": at, "kind": kind, "host": chat.0, "session": chat.1}));
        let n = self.queue.len();
        if n > QUEUE_MAX {
            self.queue.drain(..n - QUEUE_MAX);
        }
    }

    /// The window looked at again: the chats open in it, the one in front (None: nobody at it).
    pub fn look(&mut self, open: &[Chat], front: Option<&Chat>) {
        if !self.on {
            return;
        }
        for chat in open {
            if !self.opened.contains(chat) {
                self.event("chat_opened", chat);
            }
        }
        self.opened = open.to_vec();
        match (front, self.front.clone()) {
            (Some(f), was) if was.as_ref() != Some(f) => {
                if let Some(was) = was {
                    self.event("chat_left", &was);
                }
                self.event("chat_front", f);
                self.front = Some(f.clone());
            }
            (None, Some(was)) => {
                self.event("chat_left", &was);
                self.front = None;
            }
            _ => {}
        }
    }

    pub fn turn_sent(&mut self, chat: &Chat) {
        if self.on {
            self.event("turn_sent", chat);
        }
    }

    /// The message to send now (hello carries none), taking the queue; None with nothing to tell.
    pub fn message(&mut self, hello: bool) -> Option<Value> {
        if self.queue.is_empty() && !hello {
            return None;
        }
        let events = std::mem::take(&mut self.queue);
        let mut msg = json!({
            "op": "telemetry", "app": self.app, "pid": std::process::id(),
            "commit": crate::prefs::started().map(|c| c.chars().take(12).collect::<String>()),
            "wire": crate::wire::constants::VERSION,
        });
        if !events.is_empty() {
            msg["events"] = Value::Array(events);
        }
        Some(msg)
    }

    /// A message the host didn't keep: its events back in the queue, for when it's there.
    pub fn give_back(&mut self, msg: &Value) {
        if let Some(events) = msg["events"].as_array() {
            let mut back = events.clone();
            back.append(&mut self.queue);
            let n = back.len();
            if n > QUEUE_MAX {
                back.drain(..n - QUEUE_MAX);
            }
            self.queue = back;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_follow_the_chat_in_front() {
        let mut r = Recorder::new("baude");
        assert!(r.heard(true, Some(1)));
        let a = ("h".to_owned(), "a".to_owned());
        let b = ("h".to_owned(), "b".to_owned());
        r.look(&[a.clone()], Some(&a));
        r.look(&[a.clone(), b.clone()], Some(&b));
        let msg = r.message(false).unwrap();
        let kinds: Vec<&str> = msg["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            [
                "chat_opened",
                "chat_front",
                "chat_opened",
                "chat_left",
                "chat_front"
            ]
        );
    }
}
