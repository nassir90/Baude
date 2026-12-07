//! Usage alerts (BaudeInternal#543), as baudelib/usagealerts.py works them out: each subscription in use here at
//! ALERT_AT% or more of one of its whole windows, as last read or as its chats' turns last said it, while that
//! window's reset is ahead, with how many of its chats are running on it. Each dismissed for every head till that
//! window resets. Worked out as the host's health is looked at, and as one's dismissed.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::server::Server;

const ALERT_AT: f64 = 95.0;
const FILE: &str = "usage_alerts_dismissed.json";

type Dismissed = (Value, Value, Option<i64>);

#[derive(Default)]
pub(crate) struct UsageAlerts {
    items: Vec<Value>,
    dismissed: Option<BTreeSet<String>>,
}

/// A dismissal as it's kept and matched: [key, window, resets] as JSON.
fn mark(d: &Dismissed) -> String {
    serde_json::to_string(&json!([d.0, d.1, d.2])).unwrap()
}

fn read(server: &Server) -> BTreeSet<String> {
    crate::state::read_json(&server.dir.join(FILE))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.as_array().is_some_and(|a| a.len() == 3))
        .map(|d| serde_json::to_string(&d).unwrap())
        .collect()
}

/// Python's round(x): to the nearest whole, ties to even.
fn round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

fn limits(server: &Server, key: &str) -> Vec<baude_accounts::Limit> {
    let read = crate::accounts::last_usage().remove(key);
    let seen = crate::accounts::seen_limits(&server.dir, key);
    let both: Vec<(f64, Vec<baude_accounts::Limit>)> = [read.map(|(at, l)| (at, l)), seen.map(|(l, at)| (at, l))]
        .into_iter()
        .flatten()
        .filter(|(_, l)| !l.is_empty())
        .collect();
    // (the latest; the first of two seen at once, as Python's max keeps it)
    both.into_iter().reduce(|a, b| if b.0 > a.0 { b } else { a }).map(|b| b.1).unwrap_or_default()
}

/// Worked out again; heads told if they've changed.
pub(crate) fn look(server: &mut Server) {
    let now = crate::state::now();
    let mut chats: BTreeMap<(String, String), i64> = BTreeMap::new();
    for s in server.sessions.values() {
        let Some(key) = crate::accounts::subscription(&s.meta) else { continue };
        if crate::state::truthy(&s.meta["archived"]) {
            continue;
        }
        let working = s.process.is_some() && s.asks.is_empty() && s.busy;
        *chats.entry((key.clone(), baude_accounts::key_provider(&key))).or_default() += i64::from(working);
    }
    if server.setup.usage_alerts.dismissed.is_none() {
        server.setup.usage_alerts.dismissed = Some(read(server));
    }
    let dismissed = server.setup.usage_alerts.dismissed.clone().unwrap_or_default();
    let mut items = vec![];
    for ((key, provider), running) in chats {
        for (window, percent, resets) in limits(server, &key) {
            let resets = resets.map(round);
            if !baude_accounts::WHOLE_WINDOWS.contains(&window.as_str())
                || percent < ALERT_AT
                || resets.is_some_and(|r| (r as f64) <= now)
            {
                continue;
            }
            if dismissed.contains(&mark(&(json!(key), json!(window), resets))) {
                continue;
            }
            let account = baude_accounts::account(&key);
            let name = account.as_ref().map_or_else(|| json!(baude_wire::py::capitalize(&provider)), |a| a["name"].clone());
            let mut item = json!({"key": key, "provider": provider, "window": window, "percent": round(percent),
                                  "name": name, "chats": running});
            if let Some(r) = resets {
                item["resets"] = json!(r);
            }
            items.push(item);
        }
    }
    let alerts = &mut server.setup.usage_alerts;
    // (reset since: forgotten)
    alerts.dismissed = Some(
        dismissed
            .into_iter()
            .filter(|d| serde_json::from_str::<Value>(d).ok().is_some_and(|v| v[2].as_f64().is_none_or(|r| r > now)))
            .collect(),
    );
    if alerts.items != items {
        alerts.items = items;
        server.info_dirty = true;
    }
}

/// Dismissed for every head, till that window resets.
pub(crate) fn dismiss(server: &mut Server, msg: &Value) {
    if server.setup.usage_alerts.dismissed.is_none() {
        server.setup.usage_alerts.dismissed = Some(read(server));
    }
    let resets = msg["resets"].as_f64().map(round);
    let d = (msg.get("key").cloned().unwrap_or(Value::Null), msg.get("window").cloned().unwrap_or(Value::Null), resets);
    let set = server.setup.usage_alerts.dismissed.as_mut().unwrap();
    set.insert(mark(&d));
    // (sorted as Python sorts the lists: by key, window, resets)
    let mut rows: Vec<Value> = set.iter().filter_map(|d| serde_json::from_str(d).ok()).collect();
    rows.sort_by(|a, b| py_cmp(a, b));
    // (a full disk: dismissed till the host restarts)
    let _ = crate::state::write_json(&server.dir.join(FILE), &json!(rows));
    look(server);
}

fn py_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            for (p, q) in x.iter().zip(y) {
                let o = py_cmp(p, q);
                if o != Equal {
                    return o;
                }
            }
            x.len().cmp(&y.len())
        }
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Number(x), Value::Number(y)) => x.as_f64().partial_cmp(&y.as_f64()).unwrap_or(Equal),
        _ => Equal,
    }
}

/// The alerts as info says them.
pub(crate) fn state(server: &Server) -> Value {
    json!(server.setup.usage_alerts.items)
}
