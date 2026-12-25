//! What the app tells this machine's host for Telemetry while it collects: its process
//! (hello, so the host samples it), and each chat event as it happens, timestamped — a chat opened in a window, the
//! chat in front (someone at the machine), left, a turn sent — queued while the host isn't there.

use baude_wire::types::{
    Telemetry, TelemetryApp, TelemetryEvent, TelemetryEventKind, TelemetryOp,
};

pub const QUEUE_MAX: usize = 1000;

/// A chat as events name it: (its host's id, its id).
pub type Chat = (String, String);

pub struct Recorder {
    pub app: TelemetryApp,
    pub on: bool,
    host_pid: Option<i64>,
    opened: Vec<Chat>,
    front: Option<Chat>,
    queue: Vec<TelemetryEvent>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new("baude")
    }
}

fn app_from_str(app: &str) -> TelemetryApp {
    match app {
        "record" => TelemetryApp::Record,
        "phone" => TelemetryApp::Phone,
        "emission" => TelemetryApp::Emission,
        _ => TelemetryApp::Baude,
    }
}

impl Recorder {
    pub fn new(app: &str) -> Self {
        Self {
            app: app_from_str(app),
            on: false,
            host_pid: None,
            opened: Vec::new(),
            front: None,
            queue: Vec::new(),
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

    fn event(&mut self, kind: TelemetryEventKind, chat: &Chat) {
        let at = (crate::when::now() * 1000.0).round() / 1000.0;
        let at_num = serde_json::Number::from_f64(at).unwrap_or_else(|| serde_json::Number::from(0));
        self.queue.push(TelemetryEvent {
            at: at_num,
            app: None,
            kind,
            host: chat.0.clone(),
            session: chat.1.clone(),
            seconds: None,
            turn: None,
            model: None,
            effort: None,
            tokens_input: None,
            tokens_cache_write: None,
            tokens_cache_read: None,
            tokens_out: None,
            tokens_in: None,
            commit: None,
            wire: None,
            // (the host's to say: whose machine it is)
            operator: None,
        });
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
                self.event(TelemetryEventKind::ChatOpened, chat);
            }
        }
        self.opened = open.to_vec();
        match (front, self.front.clone()) {
            (Some(f), was) if was.as_ref() != Some(f) => {
                if let Some(was) = was {
                    self.event(TelemetryEventKind::ChatLeft, &was);
                }
                self.event(TelemetryEventKind::ChatFront, f);
                self.front = Some(f.clone());
            }
            (None, Some(was)) => {
                self.event(TelemetryEventKind::ChatLeft, &was);
                self.front = None;
            }
            _ => {}
        }
    }

    pub fn turn_sent(&mut self, chat: &Chat) {
        if self.on {
            self.event(TelemetryEventKind::TurnSent, chat);
        }
    }

    /// The message to send now (hello carries none), taking the queue; None with nothing to tell.
    pub fn message(&mut self, hello: bool) -> Option<Telemetry> {
        // (the app's panics since (crash.rs): told as errors)
        let errors = crate::crash::take();
        // (what was used and run since the last row, once a minute: counters.rs)
        let app = serde_json::to_value(&self.app).ok().and_then(|v| serde_json::from_value(v).ok());
        let counted = app.is_some().then(crate::counters::take).flatten();
        if self.queue.is_empty() && !hello && errors.is_empty() && counted.is_none() {
            return None;
        }
        let counters = counted.zip(app).map(|((from, at, counts), app)| baude_wire::types::TelemetryCounters {
            at: serde_json::Number::from_f64(at).unwrap_or_else(|| 0.into()),
            from: serde_json::Number::from_f64(from).unwrap_or_else(|| 0.into()),
            app,
            counts,
            commit: Some(crate::prefs::started().map(|c| c.chars().take(12).collect())),
            wire: Some(Some(i64::from(crate::wire::constants::VERSION).into())),
            span: None,
        });
        let events = std::mem::take(&mut self.queue);
        Some(Telemetry {
            op: TelemetryOp::Value,
            req: None,
            trace: None,
            app: self.app,
            pid: i64::from(std::process::id()).into(),
            events: (!events.is_empty()).then_some(events),
            links: None,
            profile: None,
            profile_error: None,
            commit: Some(crate::prefs::started().map(|c| c.chars().take(12).collect())),
            wire: Some(Some(i64::from(crate::wire::constants::VERSION).into())),
            errors: (!errors.is_empty()).then_some(errors),
            counters: counters.map(Some),
            memory: None,
        })
    }

    /// A message the host didn't keep: its events back in the queue, for when it's there.
    pub fn give_back(&mut self, msg: &Telemetry) {
        if let Some(errors) = &msg.errors {
            crate::crash::give_back(errors.clone());
        }
        if let Some(Some(counters)) = &msg.counters {
            crate::counters::give_back(&counters.counts);
        }
        if let Some(events) = &msg.events {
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
        let kinds: Vec<TelemetryEventKind> = msg
            .events
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                TelemetryEventKind::ChatOpened,
                TelemetryEventKind::ChatFront,
                TelemetryEventKind::ChatOpened,
                TelemetryEventKind::ChatLeft,
                TelemetryEventKind::ChatFront,
            ]
        );
    }
}
