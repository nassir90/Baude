//! Usage alerts (Python's usagealerts.py, BaudeInternal#543): each subscription in use here at ALERT_AT% or more of
//! one of its whole windows (five_hour, seven_day), as last read or as its chats' turns last said it, while that
//! window's reset is ahead; with how many of its chats are running on it. Every head lists them in its Inbox's
//! Warnings (info's usage_alerts), each dismissed for everyone till that window resets (usage_alert_dismiss).
//!
//! Worked out again as the host's health is looked at (as Python's health watch does) and as one's dismissed, from the
//! subscriptions accounts.rs knows the chats here are on.

use std::collections::BTreeMap;

use baude_wire::types as wire;
use serde_json::{Value, json};

use crate::{server::Server, state::now};

const ALERT_AT: f64 = 95.0;
const FILE: &str = "usage_alerts_dismissed.json";

/// A dismissed alert: its subscription's usage key, its window, and when that window resets.
type Dismissed = (String, String, Option<i64>);

#[derive(Default)]
pub(crate) struct UsageAlerts {
    pub items: Vec<wire::UsageAlert>,
    dismissed: Vec<Dismissed>,
}

/// One subscription in use here, as accounts knows it: its usage key, provider, account's name (None: the CLI's own
/// sign-in), how many of its chats are running, and its limits [(window, percent, resets)].
struct Subscription {
    key: String,
    provider: String,
    name: Option<String>,
    running: u64,
    limits: Vec<baude_accounts::Limit>,
}

/// A subscription's limits: the latest of those last read and those its chats' turns last said.
fn limits(server: &Server, key: &str) -> Vec<baude_accounts::Limit> {
    let read = crate::accounts::last_usage().remove(key);
    let seen = crate::accounts::seen_limits(&server.dir, key);
    [read, seen.map(|(l, at)| (at, l))]
        .into_iter()
        .flatten()
        .filter(|(_, l)| !l.is_empty())
        .reduce(|a, b| if b.0 > a.0 { b } else { a })
        .map(|b| b.1)
        .unwrap_or_default()
}

/// The subscriptions the chats here are on (archived ones' left out), each with how many of its chats are working.
fn subscriptions(server: &Server) -> Vec<Subscription> {
    let mut chats: BTreeMap<(String, String), u64> = BTreeMap::new();
    for s in server.sessions.values() {
        let Some(key) = crate::accounts::subscription(&s.meta) else {
            continue;
        };
        if s.meta.archived {
            continue;
        }
        let working = s.process.is_some() && s.asks.is_empty() && s.busy;
        *chats.entry((key.clone(), baude_accounts::key_provider(&key))).or_default() += u64::from(working);
    }
    chats
        .into_iter()
        .map(|((key, provider), running)| {
            let name = baude_accounts::account(&key).and_then(|a| a["name"].as_str().map(str::to_owned));
            let limits = limits(server, &key);
            Subscription { key, provider, name, running, limits }
        })
        .collect()
}

fn round(f: f64) -> i64 {
    f.round_ties_even() as i64
}

impl UsageAlerts {
    pub fn load(dir: &std::path::Path) -> Self {
        let kept: Vec<(String, String, Option<f64>)> = std::fs::read(dir.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let mut dismissed = Vec::new();
        for (key, window, resets) in kept {
            let one = (key, window, resets.map(round));
            if !dismissed.contains(&one) {
                dismissed.push(one);
            }
        }
        Self { items: Vec::new(), dismissed }
    }

    fn write(&self, dir: &std::path::Path) {
        let mut all = self.dismissed.clone();
        all.sort();
        let _ = crate::atomic::write_json(&dir.join(FILE), &json!(all), None, crate::atomic::Options::default());
    }
}

/// Worked out again from the subscriptions in use here; info said anew if they've changed.
pub(crate) fn look(server: &mut Server) {
    let at = now();
    let subscriptions = subscriptions(server);
    let alerts = &server.usage_alerts;
    let mut items = Vec::new();
    for sub in &subscriptions {
        for (window, percent, resets) in &sub.limits {
            let resets = resets.map(round);
            if !baude_accounts::WHOLE_WINDOWS.contains(&window.as_str())
                || *percent < ALERT_AT
                || resets.is_some_and(|r| (r as f64) <= at)
            {
                continue;
            }
            if alerts.dismissed.contains(&(sub.key.clone(), window.clone(), resets)) {
                continue;
            }
            items.push(wire::UsageAlert {
                key: sub.key.clone(),
                provider: sub.provider.clone(),
                name: sub.name.clone().unwrap_or_else(|| crate::text::capitalize(&sub.provider)),
                window: window.clone(),
                percent: round(*percent).into(),
                resets: resets.map(Into::into),
                chats: (sub.running as i64).into(),
            });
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
pub(crate) fn dismiss(server: &mut Server, d: &wire::UsageAlertDismiss, req: Option<Option<baude_wire::Integer>>) -> Value {
    let resets = d.resets.clone().flatten().and_then(|r| r.as_f64()).map(round);
    let one = (d.key.clone(), d.window.clone(), resets);
    let alerts = &mut server.usage_alerts;
    if !alerts.dismissed.contains(&one) {
        alerts.dismissed.push(one);
    }
    alerts.write(&server.dir);
    look(server);
    crate::server::reply(&json!({"req": req}), "accepted", json!({}))
}
