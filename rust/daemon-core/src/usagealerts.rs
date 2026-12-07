//! Usage alerts (Python's usagealerts.py, BaudeInternal#543): each subscription in use here at ALERT_AT% or more of
//! one of its whole windows (five_hour, seven_day), as last read or as its chats' turns last said it, while that
//! window's reset is ahead; with how many of its chats are running on it. Every head lists them in its Inbox's
//! Warnings (info's usage_alerts), each dismissed for everyone till that window resets (usage_alert_dismiss).
//!
//! The subscriptions and their limits are accounts' (BaudeInternal#603): its port calls look with them as the host's
//! health is looked at, as Python's health watch does.

use serde_json::{Value, json};

use crate::{
    server::{Server, reply},
    state::{now, read_json},
};

const ALERT_AT: f64 = 95.0;
const FILE: &str = "usage_alerts_dismissed.json";
const WHOLE_WINDOWS: &[&str] = &["five_hour", "seven_day"];

type Dismissed = (Value, Value, Option<i64>);

#[derive(Default)]
pub(crate) struct UsageAlerts {
    pub items: Vec<Value>,
    dismissed: Vec<Dismissed>,
}

/// One subscription in use here, as accounts knows it: its usage key, provider, account's name (None: the CLI's own
/// sign-in), how many of its chats are running, and its limits [(window, percent, resets)].
#[allow(dead_code)] // (till accounts' port, #603, looks with them)
pub(crate) struct Subscription {
    pub key: String,
    pub provider: String,
    pub name: Option<String>,
    pub running: u64,
    pub limits: Vec<(String, f64, Option<f64>)>,
}

/// Python's round() of a float: halves to even.
fn round(f: f64) -> i64 {
    let r = f.round();
    if (f - f.trunc()).abs() == 0.5 && (r as i64) % 2 != 0 { (r - f.signum()) as i64 } else { r as i64 }
}

impl UsageAlerts {
    pub fn load(dir: &std::path::Path) -> Self {
        let kept = read_json(&dir.join(FILE)).unwrap_or(Value::Null);
        let mut dismissed = Vec::new();
        for d in kept.as_array().into_iter().flatten() {
            if let Some(d) = d.as_array().filter(|d| d.len() == 3) {
                let one = (d[0].clone(), d[1].clone(), d[2].as_f64().map(round));
                if !dismissed.contains(&one) {
                    dismissed.push(one);
                }
            }
        }
        Self { items: Vec::new(), dismissed }
    }

    fn write(&self, dir: &std::path::Path) {
        let mut all: Vec<Value> = self.dismissed.iter().map(|(k, w, r)| json!([k, w, r])).collect();
        all.sort_by(|a, b| py_cmp(a, b));
        let _ = crate::atomic::write_json(&dir.join(FILE), &json!(all), None, crate::atomic::Options::default());
    }
}

/// Python's ordering of the lists sorted ([key, window, resets]: strings, then numbers with None first as Python
/// can't order None against numbers; ties kept as they are).
fn py_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    let key = |v: &Value| -> (String, String, Option<i64>) {
        (crate::state::text(&v[0]).unwrap_or_default().to_owned(), crate::state::text(&v[1]).unwrap_or_default().to_owned(), v[2].as_i64())
    };
    key(a).cmp(&key(b))
}

/// Worked out again from the subscriptions in use here; info said anew if they've changed.
#[allow(dead_code)] // (till accounts' port, #603, looks with them)
pub(crate) fn look(server: &mut Server, mut subscriptions: Vec<Subscription>) {
    let at = now();
    subscriptions.sort_by(|a, b| (&a.key, &a.provider).cmp(&(&b.key, &b.provider)));
    let alerts = &server.usage_alerts;
    let mut items = Vec::new();
    for sub in &subscriptions {
        for (window, percent, resets) in &sub.limits {
            let resets = resets.map(round);
            if !WHOLE_WINDOWS.contains(&window.as_str()) || *percent < ALERT_AT || resets.is_some_and(|r| (r as f64) <= at) {
                continue;
            }
            if alerts.dismissed.contains(&(json!(sub.key), json!(window), resets)) {
                continue;
            }
            let name = sub.name.clone().unwrap_or_else(|| baude_wire::py::capitalize(&sub.provider));
            let mut item = json!({"key": sub.key, "provider": sub.provider, "window": window, "percent": round(*percent),
                                  "name": name, "chats": sub.running});
            if let Some(r) = resets {
                item["resets"] = json!(r);
            }
            items.push(item);
        }
    }
    let alerts = &mut server.usage_alerts;
    alerts.dismissed.retain(|d| d.2.is_none_or(|r| r as f64 > at));
    if alerts.items != items {
        alerts.items = items;
        server.info_dirty = true;
    }
}

/// usage_alert_dismiss: dismissed for every head, till that window resets.
pub(crate) fn dismiss(server: &mut Server, msg: &Value) -> Value {
    let resets = msg["resets"].as_f64().map(round);
    let one = (msg["key"].clone(), msg["window"].clone(), resets);
    let alerts = &mut server.usage_alerts;
    if !alerts.dismissed.contains(&one) {
        alerts.dismissed.push(one.clone());
    }
    alerts.write(&server.dir);
    let before = alerts.items.len();
    alerts
        .items
        .retain(|item| !(item["key"] == one.0 && item["window"] == one.1 && item["resets"].as_i64() == one.2));
    if alerts.items.len() != before {
        server.info_dirty = true;
    }
    reply(msg, "accepted", json!({}))
}
