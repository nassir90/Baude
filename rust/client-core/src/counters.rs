//! How many times each thing a head did was used or run, and how long it took (counters.py; the wire's TelemetryCount):
//! a wire op asked of a host (each answer's wait), a menu item or a screen opened (by its schema/ui name). A count is a
//! number added to in memory; take() gives what's counted since it was last taken as one row (TelemetryCounters) about
//! once a minute (FLUSH_S), for the machine's host to keep: Settings → Telemetry's Most Used and Slowest (P557-1).

use std::{collections::BTreeMap, sync::Mutex};

use baude_wire::types::{TelemetryCount, TelemetryCountKind};

/// A row a minute, a process (counters.FLUSH_S).
pub const FLUSH_S: f64 = 60.;
const NAME_MAX: usize = 200;

#[derive(Default)]
struct Counts {
    /// (kind's word, name) → (times, seconds, the longest).
    counts: BTreeMap<(String, String), (i64, f64, f64)>,
    since: f64,
    flush: Option<f64>,
    /// Telemetry collected (set_on): None till the host's said (counted, dropped if it says off), nothing counted
    /// once it's said off.
    on: Option<bool>,
}

static COUNTS: Mutex<Option<Counts>> = Mutex::new(None);

fn word(kind: &TelemetryCountKind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// kind's name used once, seconds its time (None: a use, not a run).
pub fn add(kind: TelemetryCountKind, name: &str, seconds: Option<f64>) {
    let name: String = name.chars().take(NAME_MAX).collect();
    let mut all = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    let c = all.get_or_insert_with(|| Counts { since: crate::rt::now(), ..Counts::default() });
    if c.on == Some(false) {
        return;
    }
    if c.counts.is_empty() {
        c.since = crate::rt::now();
    }
    let entry = c.counts.entry((word(&kind), name)).or_default();
    entry.0 += 1;
    if let Some(s) = seconds.filter(|s| *s > 0.) {
        entry.1 += s;
        entry.2 = entry.2.max(s);
    }
}

/// Whether telemetry's collected (the machine's host says): turned off, what's counted is dropped, and nothing's
/// counted till it's on again (nothing used before the person agreed is ever sent).
pub fn set_on(on: bool) {
    let mut all = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    let c = all.get_or_insert_with(|| Counts { since: crate::rt::now(), ..Counts::default() });
    if !on {
        c.counts.clear();
    }
    c.on = Some(on);
}

/// How often what's counted is taken (a scene's sooner: its shot shows them).
pub fn set_flush(seconds: f64) {
    let mut all = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    all.get_or_insert_with(|| Counts { since: crate::rt::now(), ..Counts::default() }).flush = Some(seconds);
}

/// What's counted since it was last taken, once FLUSH_S has passed: (from, at, the counts), and counting starts
/// again; None before then, or with nothing counted.
pub fn take() -> Option<(f64, f64, Vec<TelemetryCount>)> {
    let mut all = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    let c = all.as_mut()?;
    let now = crate::rt::now();
    if c.counts.is_empty() || now - c.since < c.flush.unwrap_or(FLUSH_S) {
        return None;
    }
    let from = std::mem::replace(&mut c.since, now);
    let counts = std::mem::take(&mut c.counts)
        .into_iter()
        .filter_map(|((kind, name), (count, seconds, max))| {
            let kind: TelemetryCountKind = serde_json::from_value(serde_json::Value::String(kind)).ok()?;
            Some(TelemetryCount {
                app: None,
                kind,
                name,
                count: count.into(),
                seconds: serde_json::Number::from_f64(seconds).unwrap_or_else(|| 0.into()),
                max: (max > 0.).then(|| serde_json::Number::from_f64(max)).flatten().map(Some),
                failures: None,
                own: None,
                within: None,
            })
        })
        .collect();
    Some((from, now, counts))
}

/// A row the host didn't keep: counted again, to go with the next.
pub fn give_back(counts: &[TelemetryCount]) {
    for c in counts {
        let n = c.count.as_number().as_i64().unwrap_or(1).max(1);
        let secs = c.seconds.as_f64().unwrap_or(0.);
        let mut all = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        let all = all.get_or_insert_with(|| Counts { since: crate::rt::now(), ..Counts::default() });
        if all.on == Some(false) {
            return;
        }
        let e = all.counts.entry((word(&c.kind), c.name.clone())).or_default();
        e.0 += n;
        e.1 += secs;
        e.2 = e.2.max(c.max.clone().flatten().and_then(|m| m.as_f64()).unwrap_or(0.));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_used_is_counted_and_taken_once_a_minute() {
        // (before the host says: counted, then dropped as it says off; off: nothing counted)
        add(TelemetryCountKind::Op, "before", Some(1.));
        set_on(false);
        add(TelemetryCountKind::Op, "before", Some(1.));
        set_on(true);
        add(TelemetryCountKind::Op, "sessions", Some(0.25));
        add(TelemetryCountKind::Op, "sessions", Some(0.75));
        add(TelemetryCountKind::Menu, "MainMenu.menu: Settings", None);
        // (not a minute yet)
        assert!(take().is_none());
        set_flush(0.);
        let (_, _, counts) = take().expect("taken");
        let op = counts.iter().find(|c| c.name == "sessions").unwrap();
        assert_eq!(op.count.as_number().as_i64(), Some(2));
        assert_eq!(op.seconds.as_f64(), Some(1.0));
        assert_eq!(op.max.clone().flatten().and_then(|m| m.as_f64()), Some(0.75));
        assert!(counts.iter().any(|c| c.name == "MainMenu.menu: Settings"));
        assert!(!counts.iter().any(|c| c.name == "before"));
        // (taken: counting again from nothing)
        assert!(take().is_none());
        // (turned off: what's counted dropped)
        add(TelemetryCountKind::Op, "sessions", Some(0.1));
        set_on(false);
        set_on(true);
        assert!(take().is_none());
        set_flush(FLUSH_S);
    }
}
