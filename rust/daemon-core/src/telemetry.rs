//! A host's telemetry, as baudelib/telemetry.py keeps it: what the apps on its machine tell it (the telemetry op's
//! events, links, counts, line profiles, memory snapshots and errors), samples of its machine every SAMPLE_S while
//! it's on (or the machine alone every MACHINE_S), all read back by telemetry_read and switched by telemetry_set.
//! Kept in the host's state folder only: telemetry/<kind>/YYYY-MM-DD.jsonl (the day of each row's time, this
//! machine's), telemetry/errors.json and telemetry/state.json, written as Python writes them.
//!
//! This process isn't Python: there's nothing of its own to line-profile by name, trace or snapshot (lineprofile's,
//! funccount's, memsnap's), so the host's row of profiling says what Python's would (its defaults, or what's named);
//! while line profiling's on, its own code is sampled instead (crate::ownwatch, with its panics, ops and lock times);
//! the apps (Baude's, Record's) still profile and send theirs, kept as Python keeps them.

use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, PoisonError, Weak},
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

use crate::machine::{self, round};

const SAMPLE_S: f64 = 5.0;
const DISK_GAP_S: f64 = 180.0;
const MACHINE_S: f64 = 60.0;
const PROCS_S: f64 = 30.0;
const AWAY_SAMPLE_S: f64 = 30.0;
const AWAY_PROCS_S: f64 = 120.0;
const AWAY_IDLE_S: f64 = 300.0;
const MINUTE_AFTER_DAYS: i32 = 1;
const HOUR_AFTER_DAYS: i32 = 7;
const MEMORY_SPANS: (i64, i64) = (600, 3600);
const KEEP_DAYS: &[(&str, i32)] = &[
    ("events", 400),
    ("metrics", 90),
    ("profiles", 30),
    ("errors", 90),
    ("counters", 90),
    ("links", 90),
    ("memory", 90),
];
const ERRORS_FLUSH_S: f64 = 1.0;
const ERRORS_KEPT: usize = 1000;
pub(crate) const LIMIT: usize = 5000;
const EVENTS_MAX: usize = 1000;
const COUNTS_FLUSH_S: f64 = 60.0;

// (the wire's enums: schema/types, checked against it by the tests)
const APPS: &[&str] = &["baude", "record", "phone", "emission"];
const PROCS: &[&str] = &["host", "baude", "record", "emission", "multiplex", "phone"];
const KINDS: &[&str] = &[
    "chat_opened",
    "chat_front",
    "chat_left",
    "turn_sent",
    "turn_ended",
];
const PROFILED: &[&str] = &["host", "baude", "record"];
const WHAT: &[&str] = &[
    "events",
    "metrics",
    "profiles",
    "usage",
    "errors",
    "counters",
    "counted",
    "links",
    "memory",
    "local_models",
];
const ERROR_APPS: &[&str] = &["host", "baude", "record", "phone", "emission"];
const ERROR_KINDS: &[&str] = &[
    "exception",
    "thread",
    "callback",
    "log",
    "wire",
    "agent_exit",
    "draft_save",
    "send",
    "page_load",
    "crash",
    "stall",
];
const CRUMB_ACTIONS: &[&str] = &["click", "menu", "open"];
const COUNT_KINDS: &[&str] = &[
    "part",
    "menu",
    "screen",
    "op",
    "callback",
    "function",
    "subprocess",
];
const FAILURES: &[&str] = &["nonzero", "signal", "timeout", "unstarted"];
const LINK_APPS: &[&str] = &["phone", "baude", "record"];
const LINK_KINDS: &[&str] = &[
    "down",
    "failed",
    "up",
    "front",
    "back",
    "screen_on",
    "screen_off",
    "idle_on",
    "idle_off",
    "network",
    "frozen",
];
const LINK_PLACES: &[&str] = &["direct", "lan", "relay", "mesh"];
const LINK_REASONS: &[&str] = &[
    "let_go",
    "silent",
    "eof",
    "server_closed",
    "socket",
    "timeout",
    "refused",
    "dns",
    "auth",
    "key",
    "no_route",
    "hello_refused",
];
const LINK_CAUSES: &[&str] = &[
    "network_lost",
    "network_changed",
    "frozen",
    "idle",
    "background",
    "screen_off",
];
const LINK_TEXT: &[&str] = &[
    "host",
    "name",
    "error",
    "said",
    "network",
    "network_before",
    "trace",
];
const LINK_SECONDS: &[&str] = &["up_seconds", "down_seconds", "frozen_seconds"];
const TEXT_MAX: usize = 200;
const EVENT_TEXT: &[&str] = &["host", "session", "turn", "model", "effort"];
const TOKENS: &[&str] = &[
    "tokens_input",
    "tokens_cache_write",
    "tokens_cache_read",
    "tokens_out",
];
const EVENT_INT: &[&str] = &[
    "tokens_input",
    "tokens_cache_write",
    "tokens_cache_read",
    "tokens_out",
    "tokens_in",
];
const USAGE_KINDS: &[(&str, &str)] = &[
    ("tokens_input", "input"),
    ("tokens_cache_write", "cache_write"),
    ("tokens_cache_read", "cache_read"),
    ("tokens_out", "output"),
    ("tokens_in", "input_with_cache"),
];
const ERROR_TEXT: &[&str] = &[
    "file",
    "function",
    "commit",
    "first_commit",
    "screen",
    "part",
    "wire_op",
];
const ERROR_LATEST: &[&str] = &[
    "message", "file", "line", "function", "stack", "commit", "wire", "screen", "part", "wire_op",
    "code", "crumbs", "trace",
];
const ERROR_TEXT_MAX: usize = 300; // (errorbook.TEXT_MAX)
const STACK_MAX: usize = 20;
const PENDING_MAX: usize = 500;
const CRUMBS_MAX: usize = 8;
const SENDERS_KEPT: usize = 5;
const NAME_MAX: usize = 200; // (counters.NAME_MAX)
const COUNTS_MAX: usize = 2000;
const WITHIN_MAX: usize = 3; // (funccount.WITHIN_MAX)
const LINES_MAX: usize = 200; // (lineprofile.LINES_MAX)
const MEM_NAME_MAX: usize = 120; // (memsnap.NAME_MAX)
const MEM_TOP: usize = 25;
const MEM_GROWERS: usize = 10;
const MEM_SITES: usize = 25;
// (aim's)
const CANDIDATES: usize = 8;
const PER: usize = 2;
const ROTATE_S: f64 = 600.0;
const SINCE_S: f64 = 86400.0;
const WEIGHT_S: f64 = 0.1;
const WEIGHT_MAX: f64 = 10.0;
const WITHIN_KINDS: &[&str] = &["part", "menu", "op"];
const OWN: &[&str] = &[
    "telemetryview",
    "uitrack",
    "baudelib.telemetry",
    "baudelib.counters",
    "baudelib.funccount",
    "baudelib.errorbook",
    "baudelib.lineprofile",
    "baudelib.uiindex",
    "baudelib.aim",
];
const ALIASES: &[&str] = &["opus", "sonnet", "haiku", "fable"];

/// lineprofile.DEFAULTS: what each process profiles before it's counted anything to pick from.
fn lp_defaults(app: &str) -> &'static [&'static str] {
    match app {
        "host" => &["baudelib.serverrun.ServerRunning.handle"],
        "baude" => &[
            "windowview.WindowView.load_history",
            "markdownview.markdown_parse",
        ],
        "record" => &["recordstore.Store.take", "markdownview.markdown_parse"],
        _ => &[],
    }
}

fn kept_days(kind: &str) -> i32 {
    KEEP_DAYS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(90, |(_, d)| *d)
}

// ---- Python's types, as the telling has them

/// _num: an int or float, not a bool.
fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|_| v.is_number())
}

/// isinstance(v, int) and not a bool.
fn int(v: &Value) -> Option<i64> {
    v.as_i64().filter(|_| v.is_i64() || v.is_u64())
}

/// _text: a non-empty string, its first n characters.
fn text(v: &Value, n: usize) -> Value {
    match v.as_str() {
        Some(s) if !s.is_empty() => json!(cut(s, n)),
        _ => Value::Null,
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// s[-n:]
fn cut_end(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn has(set: &[&str], v: &Value) -> bool {
    v.as_str().is_some_and(|s| set.contains(&s))
}

/// The value a JSON number is as Python's int(x) of it: an int as it is, a float truncated.
fn as_int(v: &Value) -> Value {
    if let Some(n) = int(v) {
        json!(n)
    } else {
        json!(num(v).unwrap_or(0.0).trunc() as i64)
    }
}

/// A row's version fields: the commit (its first 12 characters) and wire version of the code that made it.
pub(crate) fn version(commit: &Value, wire: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert(
        "commit".into(),
        match commit.as_str() {
            Some(c) if !c.is_empty() => json!(cut(c, 12)),
            _ => Value::Null,
        },
    );
    out.insert("wire".into(), int(wire).map_or(Value::Null, |w| json!(w)));
    out
}

fn with_ver(mut out: Map<String, Value>, ver: Option<&Map<String, Value>>) -> Map<String, Value> {
    if let Some(ver) = ver {
        for (k, v) in ver {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// A turn's result's tokens, each kind apart (TOKENS).
pub(crate) fn tokens_of(msg: &Value) -> Map<String, Value> {
    let (parts, keys): (Vec<&Value>, [&str; 4]) =
        if let Some(by) = msg["model_usage_since_last_result"].as_object() {
            (
                by.values().filter(|m| m.is_object()).collect(),
                [
                    "inputTokens",
                    "cacheCreationInputTokens",
                    "cacheReadInputTokens",
                    "outputTokens",
                ],
            )
        } else {
            (
                if msg["usage"].is_object() {
                    vec![&msg["usage"]]
                } else {
                    vec![]
                },
                [
                    "input_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                    "output_tokens",
                ],
            )
        };
    let mut out = Map::new();
    for (name, key) in TOKENS.iter().zip(keys) {
        let sum: i64 = parts
            .iter()
            .filter_map(|p| num(&p[key]))
            .map(|n| (n.trunc() as i64).max(0))
            .sum();
        out.insert((*name).into(), json!(sum));
    }
    out
}

/// A told event as it's kept, or None.
fn event_of(e: &Value, app: &str, ver: Option<&Map<String, Value>>) -> Option<Value> {
    if !e.is_object() || !has(KINDS, &e["kind"]) {
        return None;
    }
    let at = num(&e["at"])?;
    let mut out = Map::new();
    out.insert("at".into(), json!(round(at, 3)));
    out.insert("app".into(), json!(app));
    out.insert("kind".into(), e["kind"].clone());
    let mut out = with_ver(out, ver);
    for k in EVENT_TEXT {
        if let Some(s) = e[*k].as_str().filter(|s| !s.is_empty()) {
            out.insert((*k).into(), json!(cut(s, TEXT_MAX)));
        }
    }
    if !out.contains_key("host") || !out.contains_key("session") {
        return None;
    }
    if let Some(s) = num(&e["seconds"]).filter(|s| *s >= 0.0) {
        out.insert("seconds".into(), json!(round(s, 3)));
    }
    for k in EVENT_INT {
        if let Some(n) = int(&e[*k]).filter(|n| *n >= 0) {
            out.insert((*k).into(), json!(n));
        }
    }
    Some(Value::Object(out))
}

/// A told link row as it's kept, or None.
fn link_of(x: &Value, app: &str, ver: Option<&Map<String, Value>>) -> Option<Value> {
    if !x.is_object() || !has(LINK_KINDS, &x["kind"]) {
        return None;
    }
    let at = num(&x["at"])?;
    let mut out = Map::new();
    out.insert("at".into(), json!(round(at, 3)));
    out.insert(
        "app".into(),
        json!(if LINK_APPS.contains(&app) {
            app
        } else {
            "phone"
        }),
    );
    out.insert("kind".into(), x["kind"].clone());
    let mut out = with_ver(out, ver);
    for k in LINK_TEXT {
        let v = text(&x[*k], TEXT_MAX);
        if !v.is_null() {
            out.insert((*k).into(), v);
        }
    }
    for (k, known) in [
        ("place", LINK_PLACES),
        ("reason", LINK_REASONS),
        ("cause", LINK_CAUSES),
    ] {
        if has(known, &x[k]) {
            out.insert(k.into(), x[k].clone());
        }
    }
    for k in LINK_SECONDS {
        if let Some(s) = num(&x[*k]).filter(|s| *s >= 0.0) {
            out.insert((*k).into(), json!(round(s, 3)));
        }
    }
    if let Some(n) = int(&x["attempts"]).filter(|n| *n >= 0) {
        out.insert("attempts".into(), json!(n));
    }
    for k in ["screen", "front", "idle"] {
        if x[k].is_boolean() {
            out.insert(k.into(), x[k].clone());
        }
    }
    Some(Value::Object(out))
}

/// aim.pick_of: a told TelemetryPick as it's kept, or None.
fn pick_of(x: &Value) -> Option<Value> {
    let function = x["function"].as_str()?;
    let count = int(&x["count"])?;
    let seconds = num(&x["seconds"])?;
    let mut out = json!({"function": cut(function, 400), "count": count, "seconds": seconds});
    if let (Some(from), Some(to)) = (num(&x["from"]), num(&x["to"])) {
        out["from"] = json!(from);
        out["to"] = json!(to);
    }
    let w = &x["within"];
    if has(WITHIN_KINDS, &w["kind"])
        && let (Some(name), Some(s), Some(each)) =
            (w["name"].as_str(), num(&w["seconds"]), num(&w["each"]))
    {
        out["within"] =
            json!({"kind": w["kind"], "name": cut(name, 400), "seconds": s, "each": each});
    }
    Some(out)
}

/// A told profile as it's kept, or None.
fn profile_of(p: &Value, app: &str, ver: Option<&Map<String, Value>>) -> Option<Value> {
    let (Some(at), Some(from)) = (num(&p["at"]), num(&p["from"])) else {
        return None;
    };
    let lines: Vec<Value> = p["lines"]
        .as_array()?
        .iter()
        .take(LINES_MAX)
        .filter_map(|x| {
            let (file, line, function, hits, seconds) = (
                x["file"].as_str()?,
                int(&x["line"])?,
                x["function"].as_str()?,
                int(&x["hits"])?,
                num(&x["seconds"])?,
            );
            Some(json!({"file": cut(file, TEXT_MAX), "line": line, "function": cut(function, TEXT_MAX),
                        "code": x["code"].as_str().map(|c| cut(c, TEXT_MAX)), "hits": hits, "seconds": seconds}))
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    let picked: Vec<Value> = list(&p["picked"])
        .iter()
        .take(CANDIDATES)
        .filter_map(pick_of)
        .collect();
    let mut out = Map::new();
    out.insert("at".into(), json!(at));
    out.insert("from".into(), json!(from));
    out.insert("app".into(), json!(app));
    out.insert("lines".into(), json!(lines));
    out.insert("picked".into(), json!(picked));
    Some(Value::Object(with_ver(out, ver)))
}

/// A told function count's own time and what it ran within, as kept, or nothing.
fn own_of(c: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(own) = num(&c["own"]).filter(|_| c["kind"] == "function") else {
        return out;
    };
    let within: Vec<Value> = list(&c["within"])
        .iter()
        .take(WITHIN_MAX)
        .filter_map(|w| {
            let (name, s) = (w["name"].as_str()?, num(&w["seconds"])?);
            has(WITHIN_KINDS, &w["kind"]).then(
                || json!({"kind": w["kind"], "name": cut(name, NAME_MAX), "seconds": round(s, 6)}),
            )
        })
        .collect();
    out.insert("own".into(), json!(round(own.max(0.0), 6)));
    out.insert("within".into(), json!(within));
    out
}

/// A told program count's failures, as kept, or nothing.
fn failures_of(c: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if c["kind"] != "subprocess" {
        return out;
    }
    let got: Map<String, Value> = c["failures"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, n)| FAILURES.contains(&k.as_str()) && int(n).is_some_and(|n| n > 0))
        .map(|(k, n)| (k.clone(), n.clone()))
        .collect();
    if !got.is_empty() {
        out.insert("failures".into(), Value::Object(got));
    }
    out
}

/// A told row of counts as it's kept, or None.
fn counters_of(row: &Value, app: &str, ver: Option<&Map<String, Value>>) -> Option<Value> {
    let (Some(at), Some(from)) = (num(&row["at"]), num(&row["from"])) else {
        return None;
    };
    let mut counts = Vec::new();
    for c in row["counts"].as_array()?.iter().take(COUNTS_MAX) {
        let (Some(name), Some(count), Some(seconds)) =
            (c["name"].as_str(), int(&c["count"]), num(&c["seconds"]))
        else {
            continue;
        };
        if !has(COUNT_KINDS, &c["kind"]) || name.is_empty() || count < 0 {
            continue;
        }
        let mut name = cut(name, NAME_MAX);
        if matches!(c["kind"].as_str(), Some("part" | "menu"))
            && let Some((entity, key)) = name.split_once("|copy:")
        {
            name = match crate::uiindex::part_by_copy(entity, key) {
                Some(part) => format!("{entity}/{part}"),
                None => format!("{entity}/({key})"),
            };
        }
        let mut one = Map::new();
        one.insert("kind".into(), c["kind"].clone());
        one.insert("name".into(), json!(name));
        one.insert("count".into(), json!(count));
        one.insert("seconds".into(), json!(round(seconds, 6)));
        one.insert(
            "max".into(),
            num(&c["max"]).map_or(Value::Null, |m| json!(round(m, 6))),
        );
        one.extend(own_of(c));
        one.extend(failures_of(c));
        counts.push(Value::Object(one));
    }
    if counts.is_empty() {
        return None;
    }
    let mut out = Map::new();
    out.insert("at".into(), json!(round(at, 3)));
    out.insert("from".into(), json!(round(from, 3)));
    out.insert("app".into(), json!(app));
    out.insert("counts".into(), json!(counts));
    Some(Value::Object(with_ver(out, ver)))
}

/// memsnap.memory_of: a told snapshot as it's kept, or None.
fn memory_of(r: &Value, app: &str, ver: Option<&Map<String, Value>>) -> Option<Value> {
    let at = num(&r["at"]).filter(|_| r.is_object())?;
    let opt_int = |v: &Value| {
        if num(v).is_some() {
            as_int(v)
        } else {
            Value::Null
        }
    };
    let mut out = Map::new();
    out.insert("at".into(), json!(round(at, 3)));
    out.insert("app".into(), json!(app));
    if let Some(pid) = int(&r["pid"]) {
        out.insert("pid".into(), json!(pid));
    }
    let mut out = with_ver(out, ver);
    for k in ["objects", "trim"] {
        if num(&r[k]).is_some() {
            out.insert(k.into(), as_int(&r[k]));
        }
    }
    if let Some(took) = num(&r["took"]).filter(|t| *t >= 0.0) {
        out.insert("took".into(), json!(round(took, 4)));
    }
    let totals: Vec<Value> = list(&r["totals"])
        .iter()
        .take(40)
        .filter_map(|t| {
            let name = t["name"].as_str()?;
            num(&t["bytes"])?;
            Some(json!({"name": cut(name, MEM_NAME_MAX), "bytes": as_int(&t["bytes"])}))
        })
        .collect();
    out.insert("totals".into(), json!(totals));
    let held: Vec<Value> = list(&r["held"])
        .iter()
        .take(MEM_TOP * 2 + MEM_GROWERS)
        .filter_map(|h| {
            let name = h["name"].as_str()?;
            num(&h["count"])?;
            Some(json!({"name": cut(name, MEM_NAME_MAX), "count": as_int(&h["count"]), "bytes": opt_int(&h["bytes"]),
                        "count_change": opt_int(&h["count_change"]), "bytes_change": opt_int(&h["bytes_change"])}))
        })
        .collect();
    out.insert("held".into(), json!(held));
    if let Some(sites) = r["sites"].as_array() {
        let sites: Vec<Value> = sites
            .iter()
            .take(MEM_SITES)
            .filter_map(|s| {
                let where_ = s["where"].as_str()?;
                num(&s["bytes"])?;
                num(&s["count"])?;
                Some(json!({"where": cut_end(where_, MEM_NAME_MAX), "bytes": as_int(&s["bytes"]),
                            "count": as_int(&s["count"]), "bytes_change": opt_int(&s["bytes_change"]),
                            "count_change": opt_int(&s["count_change"])}))
            })
            .collect();
        out.insert("sites".into(), json!(sites));
    }
    Some(Value::Object(out))
}

fn crumb_of(c: &Value) -> Option<Value> {
    let at = num(&c["at"]).filter(|_| c.is_object())?;
    if !has(CRUMB_ACTIONS, &c["action"]) {
        return None;
    }
    let mut out = Map::new();
    out.insert("at".into(), json!(round(at, 3)));
    out.insert("action".into(), c["action"].clone());
    for k in ["screen", "part", "widget"] {
        out.insert(k.into(), text(&c[k], TEXT_MAX));
    }
    Some(Value::Object(out))
}

/// wire.is_trace_id: lowercase hex of a trace's (32) or a span's (16) length, not all zeros.
fn is_trace_id(v: &Value, span: bool) -> bool {
    let n = if span { 16 } else { 32 };
    v.as_str().is_some_and(|s| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && s.bytes().any(|b| b != b'0')
    })
}

fn from_of(f: &Value) -> Value {
    let pid = int(&f["pid"]).map_or(Value::Null, |p| json!(p));
    let app = text(&f["app"], TEXT_MAX);
    json!({"app": if app.is_null() { json!("?") } else { app }, "host": text(&f["host"], TEXT_MAX), "pid": pid,
           "commit": text(&f["commit"], 12)})
}

fn trace_of(t: &Value) -> Value {
    if !t.is_object() || !is_trace_id(&t["id"], false) || !is_trace_id(&t["span"], true) {
        return Value::Null;
    }
    json!({"id": t["id"], "span": t["span"],
           "parent": if is_trace_id(&t["parent"], true) { t["parent"].clone() } else { Value::Null },
           "from": from_of(&t["from"])})
}

fn sender_key(s: &Value) -> (String, String, String) {
    (
        s["app"].to_string(),
        s["host"].to_string(),
        s["commit"].to_string(),
    )
}

fn senders_of(rows: &Value) -> Vec<Value> {
    let told: Vec<Value> = list(rows)
        .iter()
        .take(50)
        .filter_map(|s| {
            let count = int(&s["count"]).filter(|c| *c > 0)?;
            let last = num(&s["last"])?;
            let mut out = from_of(s);
            out["trace"] = if is_trace_id(&s["trace"], false) {
                s["trace"].clone()
            } else {
                Value::Null
            };
            out["count"] = json!(count);
            out["last"] = json!(round(last, 3));
            Some(out)
        })
        .collect();
    merge_senders(&[], &told)
}

/// Two lists of senders as one: each sender's counts added, its latest pid and trace, the latest SENDERS_KEPT.
fn merge_senders(old: &[Value], new: &[Value]) -> Vec<Value> {
    let mut out: Vec<((String, String, String), Value)> = Vec::new();
    for s in new.iter().rev().chain(old) {
        let key = sender_key(s);
        match out.iter_mut().find(|(k, _)| *k == key) {
            None => out.push((key, s.clone())),
            Some((_, got)) => {
                if s["last"].as_f64() > got["last"].as_f64() {
                    got["pid"] = s["pid"].clone();
                    got["trace"] = s["trace"].clone();
                    got["last"] = s["last"].clone();
                }
                got["count"] =
                    json!(got["count"].as_i64().unwrap_or(0) + s["count"].as_i64().unwrap_or(0));
            }
        }
    }
    let mut out: Vec<Value> = out.into_iter().map(|(_, v)| v).collect();
    out.sort_by(|a, b| {
        b["last"]
            .as_f64()
            .partial_cmp(&a["last"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out.truncate(SENDERS_KEPT);
    out
}

/// A told error as it's kept, or None.
fn error_of(e: &Value, app: &str, ver: Option<&Map<String, Value>>) -> Option<Value> {
    if !e.is_object() || !has(ERROR_KINDS, &e["kind"]) {
        return None;
    }
    let (fingerprint, type_) = (e["fingerprint"].as_str()?, e["type"].as_str()?);
    if fingerprint.is_empty() || type_.is_empty() {
        return None;
    }
    let (first, last) = (num(&e["first"])?, num(&e["last"])?);
    let count = int(&e["count"]).filter(|c| *c >= 1)?;
    let app = if has(ERROR_APPS, &e["app"]) && app == "host" {
        e["app"].as_str().unwrap_or(app)
    } else {
        app
    };
    let message = text(&e["message"], ERROR_TEXT_MAX);
    let mut out = Map::new();
    out.insert("app".into(), json!(app));
    out.insert("kind".into(), e["kind"].clone());
    out.insert("fingerprint".into(), json!(cut(fingerprint, TEXT_MAX)));
    out.insert("type".into(), json!(cut(type_, TEXT_MAX)));
    out.insert(
        "message".into(),
        if message.is_null() {
            json!("")
        } else {
            message
        },
    );
    out.insert("count".into(), json!(count));
    out.insert("first".into(), json!(round(first, 3)));
    out.insert("last".into(), json!(round(last, 3)));
    for k in ERROR_TEXT {
        out.insert((*k).into(), text(&e[*k], TEXT_MAX));
    }
    out.insert(
        "line".into(),
        int(&e["line"]).map_or(Value::Null, |n| json!(n)),
    );
    out.insert(
        "wire".into(),
        int(&e["wire"]).map_or(Value::Null, |n| json!(n)),
    );
    out.insert(
        "code".into(),
        if e["code"].is_string() || int(&e["code"]).is_some() {
            e["code"].clone()
        } else {
            Value::Null
        },
    );
    let stack: Vec<String> = list(&e["stack"])
        .iter()
        .filter_map(Value::as_str)
        .map(|x| cut(x, TEXT_MAX))
        .collect();
    let stack = stack[stack.len().saturating_sub(STACK_MAX)..].to_vec();
    out.insert("stack".into(), json!(stack));
    let crumbs = list(&e["crumbs"]);
    let crumbs: Vec<Value> = crumbs[crumbs.len().saturating_sub(CRUMBS_MAX)..]
        .iter()
        .filter_map(crumb_of)
        .collect();
    out.insert("crumbs".into(), json!(crumbs));
    out.insert("trace".into(), trace_of(&e["trace"]));
    out.insert("senders".into(), json!(senders_of(&e["senders"])));
    if list(&out["senders"]).is_empty() && app == "host" && e["trace"].get("from").is_some() {
        let mut s = from_of(&e["trace"]["from"]);
        s["trace"] = out["trace"].get("id").cloned().unwrap_or(Value::Null);
        s["count"] = out["count"].clone();
        s["last"] = out["last"].clone();
        out.insert("senders".into(), json!([s]));
    }
    if let Some(ver) = ver
        && out["commit"].is_null()
        && out["wire"].is_null()
    {
        for (k, v) in ver {
            out.insert(k.clone(), v.clone());
        }
    }
    if out["first_commit"].is_null() {
        out.insert("first_commit".into(), out["commit"].clone());
    }
    Some(Value::Object(out))
}

// ---- added up

type CountKey = (Value, String, String);

/// Rows of counts added up: by process, kind and name, the most times first; legacy added in.
pub(crate) fn counted(rows: &[Value], legacy: &[(String, &str, String, i64, f64)]) -> Vec<Value> {
    let mut out: Vec<(CountKey, (i64, f64, f64))> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut own: HashMap<String, (f64, Vec<((String, String), f64)>)> = HashMap::new();
    let mut failed: HashMap<String, Map<String, Value>> = HashMap::new();
    let key_text = |k: &CountKey| format!("{}\u{0}{}\u{0}{}", k.0, k.1, k.2);
    let mut slot = |key: CountKey, out: &mut Vec<(CountKey, (i64, f64, f64))>| -> usize {
        let t = key_text(&key);
        *index.entry(t).or_insert_with(|| {
            out.push((key, (0, 0.0, 0.0)));
            out.len() - 1
        })
    };
    for r in rows {
        for c in list(&r["counts"]) {
            let key: CountKey = (
                r["app"].clone(),
                c["kind"].as_str().unwrap_or("").into(),
                c["name"].as_str().unwrap_or("").into(),
            );
            let kt = key_text(&key);
            let i = slot(key, &mut out);
            let got = &mut out[i].1;
            got.0 += c["count"].as_i64().unwrap_or(0);
            got.1 += c["seconds"].as_f64().unwrap_or(0.0);
            got.2 = got.2.max(c["max"].as_f64().unwrap_or(0.0));
            for (how, n) in c["failures"].as_object().into_iter().flatten() {
                let mine = failed.entry(kt.clone()).or_default();
                let before = mine.get(how).and_then(Value::as_i64).unwrap_or(0);
                mine.insert(how.clone(), json!(before + n.as_i64().unwrap_or(0)));
            }
            if c.get("own").is_some() {
                let mine = own.entry(kt.clone()).or_insert((0.0, Vec::new()));
                mine.0 += c["own"].as_f64().unwrap_or(0.0);
                for w in list(&c["within"]) {
                    let wk = (
                        w["kind"].as_str().unwrap_or("").to_owned(),
                        w["name"].as_str().unwrap_or("").to_owned(),
                    );
                    let s = w["seconds"].as_f64().unwrap_or(0.0);
                    match mine.1.iter_mut().find(|(k, _)| *k == wk) {
                        Some((_, total)) => *total += s,
                        None => mine.1.push((wk, s)),
                    }
                }
            }
        }
    }
    for (app, kind, name, count, seconds) in legacy {
        let i = slot((json!(app), (*kind).into(), name.clone()), &mut out);
        out[i].1.0 += count;
        out[i].1.1 += seconds;
    }
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by(|&a, &b| {
        let (ka, va) = &out[a];
        let (kb, vb) = &out[b];
        (ka.1 == "function")
            .cmp(&(kb.1 == "function"))
            .then(vb.0.cmp(&va.0))
            .then(vb.1.partial_cmp(&va.1).unwrap_or(std::cmp::Ordering::Equal))
            .then(ka.2.cmp(&kb.2))
    });
    order
        .into_iter()
        .map(|i| {
            let ((a, k, n), (c, s, m)) = &out[i];
            let kt = key_text(&(a.clone(), k.clone(), n.clone()));
            let mut row = Map::new();
            row.insert("app".into(), a.clone());
            row.insert("kind".into(), json!(k));
            row.insert("name".into(), json!(n));
            row.insert("count".into(), json!(c));
            row.insert("seconds".into(), json!(round(*s, 6)));
            row.insert(
                "max".into(),
                if *m != 0.0 {
                    json!(round(*m, 6))
                } else {
                    Value::Null
                },
            );
            if let Some((own_s, within)) = own.get(&kt) {
                // (counters.own_of: the most first, WITHIN_MAX of them, those above 0)
                let mut within = within.clone();
                within.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                within.truncate(WITHIN_MAX);
                row.insert("own".into(), json!(round(*own_s, 6)));
                row.insert(
                    "within".into(),
                    json!(
                        within
                            .iter()
                            .filter(|(_, s)| *s > 0.0)
                            .map(
                                |((k, n), s)| json!({"kind": k, "name": n, "seconds": round(*s, 6)})
                            )
                            .collect::<Vec<_>>()
                    ),
                );
            }
            if let Some(f) = failed.get(&kt) {
                row.insert("failures".into(), Value::Object(f.clone()));
            }
            Value::Object(row)
        })
        .collect()
}

/// aim.picks: what app's process profiles now, PER of its candidates in turn by the ROTATE_S window now is in.
fn aim_picks(app: &str, counted: &[Value], now: f64) -> Vec<Value> {
    let ours = |name: &str| {
        let (module, qual) = name.split_once(':').unwrap_or((name, ""));
        OWN.contains(&module)
            || qual
                .rsplit('.')
                .next()
                .unwrap_or("")
                .starts_with("telemetry")
    };
    let mut each: HashMap<(String, String), f64> = HashMap::new();
    for c in counted {
        if c["app"] == app && has(WITHIN_KINDS, &c["kind"]) && c["count"].as_i64().unwrap_or(0) != 0
        {
            each.insert(
                (
                    c["kind"].as_str().unwrap_or("").into(),
                    c["name"].as_str().unwrap_or("").into(),
                ),
                c["seconds"].as_f64().unwrap_or(0.0) / c["count"].as_f64().unwrap_or(1.0),
            );
        }
    }
    let mut scored: Vec<(f64, Value)> = Vec::new();
    for c in counted {
        let name = c["name"].as_str().unwrap_or("");
        if c["app"] != app
            || c["kind"] != "function"
            || !name.contains(':')
            || name.contains('<')
            || ours(name)
        {
            continue;
        }
        let own = c["own"].as_f64().unwrap_or(0.0);
        if own <= 0.0 {
            continue;
        }
        let (mut score, mut most, mut most_w): (f64, Option<Value>, f64) = (own, None, 0.0);
        for w in list(&c["within"]) {
            let mean = *each
                .get(&(
                    w["kind"].as_str().unwrap_or("").into(),
                    w["name"].as_str().unwrap_or("").into(),
                ))
                .unwrap_or(&0.0);
            let weighted = w["seconds"].as_f64().unwrap_or(0.0) * (mean / WEIGHT_S).min(WEIGHT_MAX);
            score += weighted;
            if most.is_none() || weighted > most_w {
                let mut m = w.clone();
                m["each"] = json!(round(mean, 6));
                most = Some(m);
                most_w = weighted;
            }
        }
        let mut pick = json!({"function": name, "count": c["count"], "seconds": round(own, 6)});
        if let Some(most) = most {
            pick["within"] = most;
        }
        scored.push((score, pick));
    }
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1["function"].as_str().cmp(&b.1["function"].as_str()))
    });
    let mut found: Vec<Value> = scored
        .into_iter()
        .take(CANDIDATES)
        .map(|(_, p)| p)
        .collect();
    found.sort_by(|a, b| a["function"].as_str().cmp(&b["function"].as_str()));
    if found.is_empty() {
        return found;
    }
    let turns = found.len().div_ceil(PER);
    let turn = ((now / ROTATE_S).floor() as i64).rem_euclid(turns as i64) as usize;
    found.into_iter().skip(turn * PER).take(PER).collect()
}

/// The family a model name is of (opus, from opus, opus[1m] or claude-opus-5-5[1m]), or None.
fn family_of(model: &Value) -> Option<&'static str> {
    let model = model.as_str()?;
    let mut plain = String::new();
    let mut depth = false;
    for c in model.chars() {
        // (re.sub(r"\[[^\]]*\]", "", model))
        match c {
            '[' if !depth => depth = true,
            ']' if depth => depth = false,
            _ if depth => {}
            _ => plain.push(c),
        }
    }
    if depth {
        // (an unclosed [ isn't a match: kept as it was)
        plain = model.to_owned();
    }
    let parts: Vec<&str> = plain.split('-').collect();
    ALIASES.iter().find(|a| parts.contains(a)).copied()
}

/// The model a turn ran on, as one name for it.
pub(crate) fn model_of(msg: &Value, model: &Value) -> Value {
    for key in ["model_usage_since_last_result", "modelUsage"] {
        let Some(by) = msg[key].as_object().filter(|b| !b.is_empty()) else {
            continue;
        };
        let used: Vec<(&String, &Value)> = by.iter().filter(|(k, _)| !k.is_empty()).collect();
        let out = |v: &Value| v["outputTokens"].as_f64().unwrap_or(0.0);
        let fam = family_of(model);
        let same: Vec<&(&String, &Value)> = used
            .iter()
            .filter(|(k, _)| family_of(&json!(k)).is_some() && family_of(&json!(k)) == fam)
            .collect();
        let pool: Vec<&(&String, &Value)> = if same.is_empty() {
            used.iter().collect()
        } else {
            same
        };
        // (max: the first of the most)
        let mut best: Option<&(&String, &Value)> = None;
        for kv in pool {
            if best.is_none_or(|b| out(kv.1) > out(b.1)) {
                best = Some(kv);
            }
        }
        if let Some(best) = best {
            return json!(best.0);
        }
    }
    model.clone()
}

/// The day a time is on this machine (datetime.date.fromtimestamp's), as YYYY-MM-DD.
fn day_of(at: f64) -> String {
    local_date(at).to_string()
}

fn local_date(at: f64) -> jiff::civil::Date {
    jiff::Timestamp::from_second(at.floor() as i64)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned(jiff::tz::TimeZone::system())
        .date()
}

/// The hosts' own turn_ended events added up (TelemetryUsage).
pub(crate) fn usage(events: &[Value]) -> Value {
    let mut ids: HashMap<&str, Vec<(f64, String)>> = HashMap::new();
    let mut sorted: Vec<&Value> = events.iter().collect();
    sorted.sort_by(|a, b| {
        a["at"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&b["at"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for e in sorted {
        if let Some(m) = e["model"].as_str().filter(|m| m.starts_with("claude-"))
            && let Some(f) = family_of(&e["model"])
        {
            ids.entry(f)
                .or_default()
                .push((e["at"].as_f64().unwrap_or(0.0), m.to_owned()));
        }
    }
    let name = |model: &Value, at: f64| -> Value {
        let Some(m) = model.as_str() else {
            return model.clone();
        };
        if m.starts_with("claude-") {
            return model.clone();
        }
        let Some(f) = family_of(model) else {
            return model.clone();
        };
        let later: Vec<&String> = ids
            .get(f)
            .into_iter()
            .flatten()
            .filter(|(t, _)| *t >= at)
            .map(|(_, m)| m)
            .collect();
        let long: Vec<&String> = later
            .iter()
            .filter(|m| m.contains("[1m]"))
            .copied()
            .collect();
        let pick: String = if m.contains("[1m]") && !long.is_empty() {
            long[0].clone()
        } else {
            later.first().map_or_else(|| m.to_owned(), |s| (*s).clone())
        };
        json!(pick)
    };
    type Table = Vec<(Value, Map<String, Value>)>;
    fn add(table: &mut Table, k: Value, e: &Value) {
        let i = match table.iter().position(|(key, _)| *key == k) {
            Some(i) => i,
            None => {
                let mut t = Map::new();
                t.insert("turns".into(), json!(0));
                t.insert("tokens".into(), json!(0));
                for (_, n) in USAGE_KINDS {
                    t.insert((*n).into(), json!(0));
                }
                table.push((k, t));
                table.len() - 1
            }
        };
        let t = &mut table[i].1;
        t["turns"] = json!(t["turns"].as_i64().unwrap_or(0) + 1);
        for (field, name) in USAGE_KINDS {
            if let Some(n) = int(&e[*field]).filter(|n| *n > 0) {
                t[*name] = json!(t[*name].as_i64().unwrap_or(0) + n);
                t["tokens"] = json!(t["tokens"].as_i64().unwrap_or(0) + n);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let (mut days, mut models, mut combos): (Table, Table, Table) = (vec![], vec![], vec![]);
    for e in events {
        if e["kind"] != "turn_ended" || e["app"] != "host" {
            continue;
        }
        let at = e["at"].as_f64().unwrap_or(0.0);
        let turn = match e.get("turn") {
            Some(t) if crate::state::truthy(t) => t.clone(),
            _ => json!(at.round_ties_even() as i64),
        };
        let key = json!([e["host"], e["session"], turn]).to_string();
        if !seen.insert(key) {
            continue;
        }
        add(&mut days, json!(day_of(at)), e);
        if e.get("model").is_some_and(crate::state::truthy) {
            let model = name(&e["model"], at);
            add(&mut models, json!([model, null]), e);
            add(
                &mut combos,
                json!([model, e.get("effort").cloned().unwrap_or(Value::Null)]),
                e,
            );
        }
    }
    days.sort_by(|a, b| a.0.as_str().cmp(&b.0.as_str()));
    let ranked = |mut table: Table| -> Vec<Value> {
        // (str of the (model, effort) tuple: Python's repr of it)
        let repr = |k: &Value| {
            let r = |v: &Value| match v {
                Value::Null => "None".to_owned(),
                Value::String(s) => format!("'{s}'"),
                other => other.to_string(),
            };
            format!("({}, {})", r(&k[0]), r(&k[1]))
        };
        table.sort_by(|a, b| {
            b.1["turns"]
                .as_i64()
                .cmp(&a.1["turns"].as_i64())
                .then(b.1["tokens"].as_i64().cmp(&a.1["tokens"].as_i64()))
                .then(repr(&a.0).cmp(&repr(&b.0)))
        });
        table
            .into_iter()
            .map(|(k, t)| {
                let mut row = Map::new();
                row.insert("model".into(), k[0].clone());
                row.insert("effort".into(), k[1].clone());
                row.extend(t);
                Value::Object(row)
            })
            .collect()
    };
    json!({
        "days": days.into_iter().map(|(d, t)| { let mut row = Map::new(); row.insert("day".into(), d); row.extend(t); Value::Object(row) }).collect::<Vec<_>>(),
        "models": ranked(models),
        "combos": ranked(combos),
    })
}

fn mean(xs: impl Iterator<Item = Value>) -> Option<f64> {
    let xs: Vec<f64> = xs.filter_map(|x| num(&x)).collect();
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

/// Samples rolled up, a row each span seconds (and each version of the code in it).
fn roll_samples(rows: &[Value], span: i64) -> Vec<Value> {
    let mut groups: Vec<((i64, Value, Value), Vec<&Value>)> = Vec::new();
    for r in rows {
        let key = (
            (r["at"].as_f64().unwrap_or(0.0) / span as f64).floor() as i64,
            r.get("commit").cloned().unwrap_or(Value::Null),
            r.get("wire").cloned().unwrap_or(Value::Null),
        );
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    groups.sort_by_key(|((b, _, _), _)| *b);
    let level = |p: &str| match p {
        "normal" => Some(0),
        "warning" => Some(1),
        "critical" => Some(2),
        _ => None,
    };
    groups
        .into_iter()
        .map(|((bucket, commit, wire), these)| {
            let loads: Vec<&Vec<Value>> =
                these.iter().filter_map(|r| r["load"].as_array()).filter(|l| l.len() == 3).collect();
            let mut row = Map::new();
            row.insert("at".into(), json!(bucket * span));
            row.insert("span".into(), json!(span));
            row.insert("commit".into(), commit);
            row.insert("wire".into(), wire);
            row.insert(
                "load".into(),
                if loads.is_empty() {
                    Value::Null
                } else {
                    json!((0..3)
                        .map(|i| round(loads.iter().map(|l| l[i].as_f64().unwrap_or(0.0)).sum::<f64>() / loads.len() as f64, 2))
                        .collect::<Vec<_>>())
                },
            );
            for k in ["memory_total", "memory_used", "swap_total", "swap_used"] {
                row.insert(k.into(), mean(these.iter().map(|r| r[k].clone())).map_or(Value::Null, |m| json!(m.trunc() as i64)));
            }
            row.insert(
                "memory_stall".into(),
                mean(these.iter().map(|r| r["memory_stall"].clone())).map_or(Value::Null, |m| json!(round(m, 2))),
            );
            let mut worst: Option<&str> = None;
            for r in &these {
                if let Some(p) = r["memory_pressure"].as_str().filter(|p| level(p).is_some())
                    && worst.is_none_or(|w| level(p) > level(w))
                {
                    worst = Some(p);
                }
            }
            row.insert("memory_pressure".into(), worst.map_or(Value::Null, |w| json!(w)));
            let mut procs: Vec<((Value, Value), Vec<&Value>)> = Vec::new();
            for r in &these {
                for p in list(&r["procs"]) {
                    let key = (p["app"].clone(), p["pid"].clone());
                    match procs.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, g)) => g.push(p),
                        None => procs.push((key, vec![p])),
                    }
                }
            }
            if !procs.is_empty() {
                row.insert(
                    "procs".into(),
                    json!(procs
                        .into_iter()
                        .map(|((a, pid), ps)| json!({
                            "app": a, "pid": pid,
                            "cpu": mean(ps.iter().map(|p| p["cpu"].clone())).map(|c| round(c, 1)),
                            "rss": mean(ps.iter().map(|p| p["rss"].clone())).map(|m| m.trunc() as i64),
                        }))
                        .collect::<Vec<_>>()),
                );
            }
            Value::Object(row)
        })
        .collect()
}

/// Rows of counts rolled up, a row each span seconds a process (and each version of its code).
fn roll_counts(rows: &[Value], span: i64) -> Vec<Value> {
    let mut groups: Vec<((i64, Value, Value, Value), Vec<&Value>)> = Vec::new();
    for r in rows {
        let key = (
            (r["at"].as_f64().unwrap_or(0.0) / span as f64).floor() as i64,
            r.get("app").cloned().unwrap_or(Value::Null),
            r.get("commit").cloned().unwrap_or(Value::Null),
            r.get("wire").cloned().unwrap_or(Value::Null),
        );
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    groups.sort_by_key(|((b, ..), _)| *b);
    groups
        .into_iter()
        .map(|((_, app, commit, wire), these)| {
            let with_app: Vec<Value> = these
                .iter()
                .map(|r| {
                    let mut r = (*r).clone();
                    r["app"] = app.clone();
                    r
                })
                .collect();
            let summed = counted(&with_app, &[]);
            let at = these
                .iter()
                .filter_map(|r| r["at"].as_f64())
                .fold(f64::MIN, f64::max);
            let from = these
                .iter()
                .filter_map(|r| r["from"].as_f64())
                .fold(f64::MAX, f64::min);
            let pick = |r: &Value, v: f64| {
                these
                    .iter()
                    .find(|x| x[if r.is_null() { "at" } else { "from" }].as_f64() == Some(v))
                    .map(|x| x[if r.is_null() { "at" } else { "from" }].clone())
            };
            let mut row = Map::new();
            row.insert("at".into(), pick(&Value::Null, at).unwrap_or(json!(at)));
            row.insert("from".into(), pick(&json!(1), from).unwrap_or(json!(from)));
            row.insert("span".into(), json!(span));
            row.insert("app".into(), app);
            row.insert("commit".into(), commit);
            row.insert("wire".into(), wire);
            row.insert(
                "counts".into(),
                json!(
                    summed
                        .into_iter()
                        .map(|c| {
                            let mut out = Map::new();
                            for k in [
                                "kind", "name", "count", "seconds", "max", "failures", "own",
                                "within",
                            ] {
                                if let Some(v) = c.get(k) {
                                    out.insert(k.into(), v.clone());
                                }
                            }
                            Value::Object(out)
                        })
                        .collect::<Vec<_>>()
                ),
            );
            Value::Object(row)
        })
        .collect()
}

/// memsnap._summed: kept items over rows in time order, each as the last row it's in had it, its changes added up.
fn summed(lists: &[&[Value]], key: &str) -> Vec<Value> {
    let mut out: Vec<(Value, Value)> = Vec::new();
    for items in lists {
        for x in *items {
            let mut x = x.clone();
            let i = out.iter().position(|(k, _)| *k == x[key]);
            if let Some(i) = i {
                for k in ["count_change", "bytes_change"] {
                    if let Some(g) = out[i].1.get(k).and_then(Value::as_i64) {
                        x[k] = json!(g + x.get(k).and_then(Value::as_i64).unwrap_or(0));
                    }
                }
                out[i].1 = x;
            } else {
                out.push((x[key].clone(), x));
            }
        }
    }
    out.into_iter().map(|(_, v)| v).collect()
}

/// memsnap.roll: snapshots rolled up, a row each span seconds a process (and each version of its code).
fn roll_memory(rows: &[Value], span: i64) -> Vec<Value> {
    let mut groups: Vec<((i64, Value, Value, Value, Value), Vec<&Value>)> = Vec::new();
    for r in rows {
        let key = (
            (r["at"].as_f64().unwrap_or(0.0) / span as f64).floor() as i64,
            r.get("app").cloned().unwrap_or(Value::Null),
            r.get("pid").cloned().unwrap_or(Value::Null),
            r.get("commit").cloned().unwrap_or(Value::Null),
            r.get("wire").cloned().unwrap_or(Value::Null),
        );
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    let repr = |k: &(i64, Value, Value, Value, Value)| {
        let r = |v: &Value| match v {
            Value::Null => "None".to_owned(),
            Value::String(s) => format!("'{s}'"),
            other => other.to_string(),
        };
        format!("({}, {}, {}, {})", r(&k.1), r(&k.2), r(&k.3), r(&k.4))
    };
    groups.sort_by(|a, b| a.0.0.cmp(&b.0.0).then(repr(&a.0).cmp(&repr(&b.0))));
    groups
        .into_iter()
        .map(|((bucket, app, pid, commit, wire), mut these)| {
            these.sort_by(|a, b| a["at"].as_f64().partial_cmp(&b["at"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
            let mut row = Map::new();
            row.insert("at".into(), json!(bucket * span));
            row.insert("span".into(), json!(span));
            row.insert("app".into(), app);
            row.insert("commit".into(), commit);
            row.insert("wire".into(), wire);
            if !pid.is_null() {
                row.insert("pid".into(), pid);
            }
            if let Some(m) = mean(these.iter().map(|r| r["objects"].clone())) {
                row.insert("objects".into(), json!(m.trunc() as i64));
            }
            if let Some(m) = mean(these.iter().map(|r| r["took"].clone())) {
                row.insert("took".into(), json!(round(m, 4)));
            }
            let trims: Vec<&Value> = these.iter().map(|r| &r["trim"]).filter(|t| num(t).is_some()).collect();
            if let Some(t) = trims.iter().copied().fold(None::<&Value>, |best, t| {
                if best.is_none_or(|b| t.as_f64() > b.as_f64()) { Some(t) } else { best }
            }) {
                row.insert("trim".into(), t.clone());
            }
            let mut by: Vec<(String, Vec<f64>)> = Vec::new();
            for r in &these {
                for t in list(&r["totals"]) {
                    let name = t["name"].as_str().unwrap_or("").to_owned();
                    let b = t["bytes"].as_f64().unwrap_or(0.0);
                    match by.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, bs)) => bs.push(b),
                        None => by.push((name, vec![b])),
                    }
                }
            }
            row.insert(
                "totals".into(),
                json!(by
                    .iter()
                    .map(|(n, bs)| json!({"name": n, "bytes": (bs.iter().sum::<f64>() / bs.len() as f64).trunc() as i64}))
                    .collect::<Vec<_>>()),
            );
            let last_row = these.last().copied().unwrap_or(&Value::Null);
            let last: Vec<&Value> = list(&last_row["held"]).iter().map(|h| &h["name"]).collect();
            let helds: Vec<&[Value]> = these.iter().map(|r| list(&r["held"])).collect();
            row.insert(
                "held".into(),
                json!(summed(&helds, "name")
                    .into_iter()
                    .filter(|h| last.contains(&&h["name"]) || h.get("count_change").is_some_and(crate::state::truthy))
                    .collect::<Vec<_>>()),
            );
            if these.iter().any(|r| r.get("sites").is_some()) {
                let last: Vec<&Value> = list(&last_row["sites"]).iter().map(|x| &x["where"]).collect();
                let sites: Vec<&[Value]> = these.iter().map(|r| list(&r["sites"])).collect();
                row.insert(
                    "sites".into(),
                    json!(summed(&sites, "where").into_iter().filter(|x| last.contains(&&x["where"])).collect::<Vec<_>>()),
                );
            }
            Value::Object(row)
        })
        .collect()
}

/// A day file of samples or counts rolled up to a row each span seconds, unless it is already.
fn roll_file(path: &Path, kind: &str, span: i64) -> std::io::Result<()> {
    let text = fs::read_to_string(path)?;
    let rows: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|r| r.is_object() && num(&r["at"]).is_some())
        .collect();
    if rows.is_empty() || rows.iter().all(|r| r["span"].as_i64().unwrap_or(0) >= span) {
        return Ok(());
    }
    let rolled = match kind {
        "metrics" => roll_samples(&rows, span),
        "memory" => roll_memory(&rows, span),
        _ => roll_counts(&rows, span),
    };
    let mut out = Vec::new();
    for r in rolled {
        out.extend(compact(&r));
        out.push(b'\n');
    }
    crate::state::write_atomic(path, &out)
}

/// A file of rows in time order, its lines from the first at start or later (and a few before), read from its end
/// back only as far as that.
fn tail_since(path: &Path, start: f64) -> std::io::Result<Vec<String>> {
    let mut f = fs::File::open(path)?;
    let end = f.seek(SeekFrom::End(0))?;
    let (mut at, mut block, mut buf) = (end, 1u64 << 16, Vec::new());
    while at > 0 {
        at = end.saturating_sub(block);
        block *= 2;
        f.seek(SeekFrom::Start(at))?;
        buf.clear();
        (&mut f).take(end - at).read_to_end(&mut buf)?;
        let parts: Vec<&[u8]> = buf.splitn(3, |&b| b == b'\n').collect();
        let first = if at > 0 && parts.len() > 1 {
            parts[1]
        } else {
            parts[0]
        };
        match serde_json::from_slice::<Value>(first) {
            Ok(v) if v.is_object() => {
                if v.get("at").and_then(Value::as_f64).unwrap_or(start) < start {
                    break;
                }
            }
            _ => continue,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
    Ok(if at > 0 {
        lines.into_iter().skip(1).collect()
    } else {
        lines
    })
}

// ---- the host's

#[derive(Default)]
struct Wake {
    stopped: Mutex<bool>,
    cv: Condvar,
}

impl Wake {
    /// Whether it was woken (stopped) within seconds.
    fn wait(&self, seconds: f64) -> bool {
        let stopped = self.stopped.lock().unwrap();
        let (stopped, _) = self
            .cv
            .wait_timeout_while(stopped, Duration::from_secs_f64(seconds), |s| !*s)
            .unwrap();
        *stopped
    }
    fn set(&self) {
        *self.stopped.lock().unwrap() = true;
        self.cv.notify_all();
    }
    fn is_set(&self) -> bool {
        *self.stopped.lock().unwrap()
    }
}

struct Inner {
    on: bool,
    profiling: bool,
    tracing: bool,
    machine: bool,
    has_lp: bool,
    named: Vec<(String, Vec<String>)>,
    errors: HashMap<String, Value>,
    picked: Vec<(String, Vec<Value>)>,
    pids: Vec<(u32, String)>,
    fronts: Vec<(u32, (String, String))>,
    cpu: HashMap<u32, (f64, f64)>,
    pruned: Option<jiff::civil::Date>,
    told_at: Instant,
    disk_was: Option<(f64, u64, u64)>,
    /// {pid: app} of the processes on its machine that tell it nothing but are sampled too (found_procs').
    found: Vec<(u32, String)>,
    wake: Arc<Wake>,
}

struct Errs {
    errs: Option<Vec<(String, Value)>>,
    due: bool,
}

/// The host's op counts (counters.Counters): kind, name -> (count, seconds, longest).
#[derive(Default)]
struct Counts {
    counts: Vec<((String, String), (i64, f64, f64))>,
    since: f64,
}

pub(crate) struct Telemetry {
    dir: PathBuf,
    ver: Map<String, Value>,
    inner: Mutex<Inner>,
    errs: Mutex<Errs>,
    write_lock: Mutex<()>,
    counts: Mutex<Counts>,
    host: Mutex<Weak<crate::ownwatch::ServerLock>>,
    me: Weak<Telemetry>,
}

impl Telemetry {
    pub(crate) fn new(state_dir: &Path, commit: Option<&str>) -> Arc<Self> {
        let dir = state_dir.join("telemetry");
        let kept = crate::state::read_json(&dir.join("state.json"))
            .filter(Value::is_object)
            .unwrap_or(json!({}));
        let on = kept["on"] != json!(false);
        let named = kept["named"].as_object().cloned().unwrap_or_default();
        let named = PROFILED
            .iter()
            .filter_map(|a| {
                named.get(*a).and_then(Value::as_array).map(|fs| {
                    (
                        (*a).to_owned(),
                        fs.iter()
                            .filter_map(|f| f.as_str().map(str::to_owned))
                            .collect(),
                    )
                })
            })
            .collect();
        Arc::new_cyclic(|me| Self {
            ver: version(
                &commit.map_or(Value::Null, |c| json!(c)),
                &json!(baude_wire::constants::VERSION),
            ),
            inner: Mutex::new(Inner {
                on,
                profiling: kept["line_profiling"] == json!(true),
                tracing: kept["trace_memory"] == json!(true),
                machine: kept.get("machine").map_or(on, |m| *m != json!(false)),
                has_lp: false,
                named,
                errors: HashMap::new(),
                picked: Vec::new(),
                pids: vec![(std::process::id(), "host".into())],
                fronts: Vec::new(),
                cpu: HashMap::new(),
                pruned: None,
                told_at: Instant::now(),
                disk_was: None,
                found: Vec::new(),
                wake: Arc::new(Wake::default()),
            }),
            errs: Mutex::new(Errs {
                errs: None,
                due: false,
            }),
            write_lock: Mutex::new(()),
            counts: Mutex::new(Counts {
                counts: Vec::new(),
                since: crate::state::now(),
            }),
            host: Mutex::new(Weak::new()),
            dir,
            me: me.clone(),
        })
    }

    /// Sampling started, if it's on; told of the server for changed().
    pub(crate) fn start(&self, host: &crate::server::Host) {
        *self.host.lock().unwrap() = Arc::downgrade(host);
        if let Some(me) = self.me.upgrade() {
            std::thread::Builder::new()
                .name("telemetry".into())
                .spawn(move || {
                    let has_lp = crate::deps::missing("line_profiler").is_none();
                    let was = machine::disk_bytes();
                    {
                        let mut inner = me.inner.lock().unwrap();
                        inner.has_lp = has_lp;
                        if let Some((r, w)) = was {
                            inner.disk_was = Some((crate::state::now(), r, w));
                        }
                    }
                    if has_lp {
                        me.changed();
                    }
                    me.run();
                })
                .ok();
        }
    }

    /// Heads told its state changed (Info's telemetry), from a thread that doesn't hold the server.
    fn changed(&self) {
        if let Some(host) = self.host.lock().unwrap().upgrade() {
            host.lock().unwrap().info_dirty = true;
        }
    }

    fn functions(inner: &Inner, app: &str) -> Vec<String> {
        if let Some((_, fs)) = inner.named.iter().find(|(a, _)| a == app) {
            return fs.clone();
        }
        let picked: Vec<String> = inner
            .picked
            .iter()
            .find(|(a, _)| a == app)
            .map(|(_, ps)| {
                ps.iter()
                    .filter_map(|p| p["function"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if !picked.is_empty() {
            return picked;
        }
        lp_defaults(app)
            .iter()
            .filter(|f| !OWN.iter().any(|o| f.starts_with(o)))
            .map(|f| (*f).to_owned())
            .collect()
    }

    /// As the wire's TelemetryState has it.
    pub(crate) fn state(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        Self::state_of(&inner)
    }

    fn state_of(inner: &Inner) -> Value {
        let profiling: Vec<Value> = PROFILED
            .iter()
            .map(|a| {
                let named = inner.named.iter().any(|(n, _)| n == a);
                let picked = if named {
                    vec![]
                } else {
                    inner.picked.iter().find(|(n, _)| n == a).map(|(_, p)| p.clone()).unwrap_or_default()
                };
                let error = if *a == "host" { Value::Null } else { inner.errors.get(*a).cloned().unwrap_or(Value::Null) };
                json!({"app": a, "functions": Self::functions(inner, a), "default": !named, "picked": picked, "error": error})
            })
            .collect();
        json!({"on": inner.on, "line_profiler": inner.has_lp, "line_profiling": inner.profiling,
               "profiling": profiling, "trace_memory": inner.tracing, "machine": inner.machine})
    }

    /// The chats in front on this machine now (Info's front).
    pub(crate) fn front(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        let mut set: Vec<&(String, String)> = inner.fronts.iter().map(|(_, f)| f).collect();
        set.sort();
        set.dedup();
        json!(
            set.into_iter()
                .map(|(h, s)| json!({"host": h, "session": s}))
                .collect::<Vec<_>>()
        )
    }

    /// The pids sampled (the host's, and each app's that's told it).
    pub(crate) fn pids(&self) -> Vec<u32> {
        self.inner
            .lock()
            .unwrap()
            .pids
            .iter()
            .map(|(p, _)| *p)
            .collect()
    }

    /// Those of its machine's processes that tell it nothing (Emission's, Multiplex's), sampled too.
    #[allow(dead_code)]
    pub(crate) fn set_found(&self, found: Vec<(u32, String)>) {
        self.inner.lock().unwrap().found = found;
    }

    /// Each process's picks again from the last day's counts (while line profiling's on): whether they changed.
    fn aim(&self, now: f64) -> bool {
        let rows = counted(&self.rows("counters", now - SINCE_S, now, 0), &[]);
        let window = json!({"from": round(now - SINCE_S, 3), "to": round(now, 3)});
        let picked: Vec<(String, Vec<Value>)> = PROFILED
            .iter()
            .map(|a| {
                let ps = aim_picks(a, &rows, now)
                    .into_iter()
                    .map(|mut p| {
                        p["from"] = window["from"].clone();
                        p["to"] = window["to"].clone();
                        p
                    })
                    .collect();
                ((*a).to_owned(), ps)
            })
            .collect();
        let mut inner = self.inner.lock().unwrap();
        if picked != inner.picked {
            inner.picked = picked;
            return true;
        }
        false
    }

    /// Sampling started again as the state has it (a thread of its own, its own wake).
    fn run(&self) {
        let (wake, on, machine) = {
            let mut inner = self.inner.lock().unwrap();
            inner.wake.set();
            inner.wake = Arc::new(Wake::default());
            (inner.wake.clone(), inner.on, inner.machine)
        };
        if (on || machine)
            && let Some(me) = self.me.upgrade()
        {
            let _ = std::thread::Builder::new()
                .name("telemetry".into())
                .spawn(move || me.sampling(&wake, on));
        }
    }

    /// Whether the host's own code is to be profiled now (telemetry and line profiling on): crate::ownwatch's.
    pub(crate) fn profiling_on(&self) -> bool {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.on && inner.profiling
    }

    /// A profile of the host's own (crate::ownwatch's sampling), kept as told ones are.
    pub(crate) fn keep_profile(&self, row: Value) {
        if let Some(p) = profile_of(&row, "host", Some(&self.ver)) {
            if let Err(e) = self.write("profiles", vec![p]) {
                eprintln!("baude-server: telemetry: profile not written: {e}");
            }
        }
    }

    /// Sampling and the host's counts stopped, its errors written (the host stopping).
    pub(crate) fn stop(&self) {
        self.inner.lock().unwrap().wake.set();
        self.flush_errors();
        self.flush_counts();
    }

    /// telemetry_set's: switched and kept, the state returned.
    pub(crate) fn set(&self, msg: &Value) -> std::io::Result<Value> {
        let has_lp = crate::deps::missing("line_profiler").is_none();
        let (rerun, aim) = {
            let mut inner = self.inner.lock().unwrap();
            inner.has_lp = has_lp;
            let sampling = (inner.on, inner.machine);
            if let Some(on) = msg["on"].as_bool()
                && on != inner.on
            {
                inner.on = on;
                if !on {
                    inner.cpu.clear();
                    inner.fronts.clear();
                }
            }
            if let Some(m) = msg["machine"].as_bool() {
                inner.machine = m;
            }
            let rerun = (inner.on, inner.machine) != sampling;
            let mut aim = false;
            if let Some(p) = msg["line_profiling"].as_bool() {
                inner.profiling = p;
                aim = p;
            }
            if let Some(t) = msg["trace_memory"].as_bool() {
                inner.tracing = t;
            }
            if let Some(app) = msg["app"].as_str().filter(|a| PROFILED.contains(a)) {
                if msg["default"] == json!(true) {
                    inner.named.retain(|(a, _)| a != app);
                    inner.errors.remove(app);
                } else if let Some(fs) = msg["functions"].as_array() {
                    let mut names: Vec<String> = Vec::new();
                    for f in fs
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|f| !f.is_empty())
                    {
                        if !names.iter().any(|n| n == f) {
                            names.push(f.to_owned());
                        }
                    }
                    match inner.named.iter_mut().find(|(a, _)| a == app) {
                        Some((_, got)) => *got = names,
                        None => inner.named.push((app.to_owned(), names)),
                    }
                    inner.errors.remove(app);
                }
            }
            (rerun, aim)
        };
        if rerun {
            self.run();
        }
        if aim {
            self.aim(crate::state::now());
        }
        let kept = {
            let inner = self.inner.lock().unwrap();
            let mut named = Map::new();
            // (Python's dict: in the order each was first named, PROFILED's at the start)
            for (a, fs) in &inner.named {
                named.insert(a.clone(), json!(fs));
            }
            json!({"on": inner.on, "line_profiling": inner.profiling, "named": named,
                   "trace_memory": inner.tracing, "machine": inner.machine})
        };
        crate::state::mkdir(&self.dir)?;
        crate::state::write_json(&self.dir.join("state.json"), &kept)?;
        self.changed();
        Ok(self.state())
    }

    /// An app's telling kept (while it's on): whether Info's telemetry or front changed.
    pub(crate) fn keep(&self, msg: &Value) -> std::io::Result<bool> {
        let Some(app) = msg["app"].as_str().filter(|a| APPS.contains(a)) else {
            return Ok(false);
        };
        let mut changed = false;
        let on = {
            let mut inner = self.inner.lock().unwrap();
            inner.told_at = Instant::now();
            inner.on
        };
        if let Some(pid) = int(&msg["pid"]).filter(|p| *p > 0).filter(|_| on) {
            let pid = pid as u32;
            let new = {
                let mut inner = self.inner.lock().unwrap();
                match inner.pids.iter_mut().find(|(p, _)| *p == pid) {
                    Some((_, a)) => {
                        *a = app.to_owned();
                        false
                    }
                    None => {
                        inner.pids.push((pid, app.to_owned()));
                        true
                    }
                }
            };
            if new && let Some((cpu, _)) = machine::proc_stats(&[pid]).get(&pid) {
                self.inner
                    .lock()
                    .unwrap()
                    .cpu
                    .entry(pid)
                    .or_insert((crate::state::now(), *cpu));
            }
        }
        if PROFILED.contains(&app) {
            let error = if msg["profile_error"].is_string() {
                msg["profile_error"].clone()
            } else {
                Value::Null
            };
            let mut inner = self.inner.lock().unwrap();
            if inner.errors.get(app).unwrap_or(&Value::Null) != &error {
                inner.errors.insert(app.to_owned(), error);
                changed = true;
            }
        }
        if !on {
            return Ok(changed);
        }
        let ver = version(&msg["commit"], &msg["wire"]);
        if msg.get("errors").is_some_and(crate::state::truthy) {
            self.keep_errors(list(&msg["errors"]), app, Some(&ver));
        }
        if !PROFILED.contains(&app) && app != "phone" {
            return Ok(changed);
        }
        let links: Vec<Value> = list(&msg["links"])
            .iter()
            .take(EVENTS_MAX)
            .filter_map(|x| link_of(x, app, Some(&ver)))
            .collect();
        if !links.is_empty() {
            self.write("links", links)?;
        }
        let events: Vec<Value> = list(&msg["events"])
            .iter()
            .take(EVENTS_MAX)
            .filter_map(|x| event_of(x, app, Some(&ver)))
            .collect();
        if !events.is_empty() {
            self.write("events", events.clone())?;
            if let Some(pid) = int(&msg["pid"])
                && self.follow_front(pid as u32, &events)
            {
                changed = true;
            }
        }
        if let Some(c) = counters_of(&msg["counters"], app, Some(&ver)) {
            self.write("counters", vec![c])?;
        }
        if PROFILED.contains(&app) {
            if let Some(p) = profile_of(&msg["profile"], app, Some(&ver)) {
                self.write("profiles", vec![p])?;
            }
            if let Some(m) = memory_of(&msg["memory"], app, Some(&ver)) {
                self.write("memory", vec![m])?;
            }
        }
        Ok(changed)
    }

    /// A turn of a session of this host's ended: kept as the host's own turn_ended.
    #[allow(dead_code)]
    pub(crate) fn turn(
        &self,
        host_id: &str,
        session_id: &str,
        msg: &Value,
        model: &Value,
        effort: &Value,
        began: Option<f64>,
    ) {
        if !self.inner.lock().unwrap().on {
            return;
        }
        let now = crate::state::now();
        let took = match began {
            Some(b) if b != 0.0 => json!(now - b),
            _ => num(&msg["duration_ms"]).map_or(Value::Null, |d| json!(d / 1000.0)),
        };
        let mut e = json!({"at": now, "kind": "turn_ended", "host": host_id, "session": session_id, "seconds": took,
                           "turn": msg["uuid"], "model": model_of(msg, model), "effort": effort});
        for (k, v) in tokens_of(msg) {
            e[k] = v;
        }
        if let Some(e) = event_of(&e, "host", Some(&self.ver)) {
            let _ = self.write("events", vec![e]);
        }
    }

    fn follow_front(&self, pid: u32, events: &[Value]) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let get = |inner: &Inner| {
            inner
                .fronts
                .iter()
                .find(|(p, _)| *p == pid)
                .map(|(_, f)| f.clone())
        };
        let before = get(&inner);
        for e in events {
            let here = (
                e["host"].as_str().unwrap_or("").to_owned(),
                e["session"].as_str().unwrap_or("").to_owned(),
            );
            if e["kind"] == "chat_front" {
                match inner.fronts.iter_mut().find(|(p, _)| *p == pid) {
                    Some((_, f)) => *f = here,
                    None => inner.fronts.push((pid, here)),
                }
            } else if e["kind"] == "chat_left" && get(&inner).as_ref() == Some(&here) {
                inner.fronts.retain(|(p, _)| *p != pid);
            }
        }
        get(&inner) != before
    }

    // ---- errors

    /// An error of the host's own, kept as one happening now.
    pub(crate) fn note(&self, err: &Value) {
        if self.inner.lock().unwrap_or_else(PoisonError::into_inner).on {
            let now = crate::state::now();
            let mut e = err.clone();
            e["count"] = json!(1);
            e["first"] = json!(now);
            e["last"] = json!(now);
            self.keep_errors(&[e], "host", Some(&self.ver.clone()));
        }
    }

    fn read_errs(&self, errs: &mut Errs) {
        if errs.errs.is_none() {
            let kept = crate::state::read_json(&self.dir.join("errors.json"));
            let kept = kept
                .as_ref()
                .map(|k| list(&k["errors"]).to_vec())
                .unwrap_or_default();
            let mut out: Vec<(String, Value)> = Vec::new();
            for e in kept {
                if e["fingerprint"].is_string() && e.get("app").is_some_and(crate::state::truthy) {
                    let key = format!(
                        "{}:{}",
                        crate::wording::plain(&e["app"]),
                        e["fingerprint"].as_str().unwrap_or("")
                    );
                    match out.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, got)) => *got = e,
                        None => out.push((key, e)),
                    }
                }
            }
            errs.errs = Some(out);
        }
    }

    fn cap_errors(errs: &mut Vec<(String, Value)>) {
        if errs.len() > ERRORS_KEPT {
            errs.sort_by(|a, b| {
                b.1["last"]
                    .as_f64()
                    .partial_cmp(&a.1["last"].as_f64())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            errs.truncate(ERRORS_KEPT);
        }
    }

    fn keep_errors(&self, errors: &[Value], app: &str, ver: Option<&Map<String, Value>>) {
        let rows: Vec<Value> = errors
            .iter()
            .take(PENDING_MAX)
            .filter_map(|e| error_of(e, app, ver))
            .collect();
        if rows.is_empty() {
            return;
        }
        {
            let mut guard = self.errs.lock().unwrap();
            self.read_errs(&mut guard);
            let errs = guard.errs.as_mut().unwrap();
            for r in rows {
                let key = format!(
                    "{}:{}",
                    r["app"].as_str().unwrap_or(""),
                    r["fingerprint"].as_str().unwrap_or("")
                );
                let Some((_, got)) = errs.iter_mut().find(|(k, _)| *k == key) else {
                    errs.push((key, r));
                    continue;
                };
                if r["last"].as_f64() >= got["last"].as_f64() {
                    for k in ERROR_LATEST {
                        got[*k] = r[*k].clone();
                    }
                }
                if !list(&r["senders"]).is_empty() {
                    got["senders"] =
                        json!(merge_senders(list(&got["senders"]), list(&r["senders"])));
                }
                let first = got["first"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .min(r["first"].as_f64().unwrap_or(0.0));
                let last = got["last"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .max(r["last"].as_f64().unwrap_or(0.0));
                let count = got["count"].as_i64().unwrap_or(0) + r["count"].as_i64().unwrap_or(0);
                // (min/max keep whichever of the two it was, int or float, as Python's do)
                let pick = |a: &Value, b: &Value, v: f64| {
                    if a.as_f64() == Some(v) {
                        a.clone()
                    } else {
                        b.clone()
                    }
                };
                got["first"] = pick(&got["first"], &r["first"], first);
                got["last"] = pick(&got["last"], &r["last"], last);
                got["count"] = json!(count);
            }
            Self::cap_errors(errs);
        }
        self.errors_soon();
    }

    fn errors_soon(&self) {
        let mut errs = self.errs.lock().unwrap();
        if !errs.due {
            errs.due = true;
            if let Some(me) = self.me.upgrade() {
                let _ = std::thread::Builder::new()
                    .name("telemetry".into())
                    .spawn(move || {
                        std::thread::sleep(Duration::from_secs_f64(ERRORS_FLUSH_S));
                        me.flush_errors();
                    });
            }
        }
    }

    pub(crate) fn flush_errors(&self) {
        let mut guard = self.errs.lock().unwrap_or_else(PoisonError::into_inner);
        guard.due = false;
        let Some(errs) = guard.errs.as_mut() else {
            return;
        };
        let old = crate::state::now() - f64::from(kept_days("errors")) * 86400.0;
        errs.retain(|(_, e)| e["last"].as_f64().unwrap_or(0.0) >= old);
        Self::cap_errors(errs);
        let body = json!({"errors": errs.iter().map(|(_, e)| e.clone()).collect::<Vec<_>>()});
        let written = crate::state::mkdir(&self.dir).and_then(|()| {
            crate::state::write_atomic(&self.dir.join("errors.json"), &compact(&body))
        });
        if let Err(e) = written {
            eprintln!(
                "baude-server: telemetry: errors not written: {}",
                crate::state::os_text(&e, None)
            );
        }
    }

    fn error_rows(&self, start: f64, end: f64, limit: usize) -> Vec<Value> {
        let mut guard = self.errs.lock().unwrap();
        self.read_errs(&mut guard);
        let mut rows: Vec<Value> = guard
            .errs
            .as_ref()
            .unwrap()
            .iter()
            .map(|(_, e)| e.clone())
            .filter(|e| {
                e["last"].as_f64().unwrap_or(0.0) >= start
                    && e["first"].as_f64().unwrap_or(0.0) <= end
            })
            .collect();
        drop(guard);
        rows.sort_by(|a, b| {
            b["last"]
                .as_f64()
                .partial_cmp(&a["last"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if limit > 0 {
            rows.truncate(limit);
        }
        rows
    }

    // ---- counts

    /// An op of the host's counted (its seconds), kept as a row every minute.
    pub(crate) fn count(&self, kind: &str, name: &str, seconds: f64) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (kind.to_owned(), cut(name, NAME_MAX));
        let room = counts.counts.len() < COUNTS_MAX;
        match counts.counts.iter_mut().find(|(k, _)| *k == key) {
            Some((_, got)) => {
                got.0 += 1;
                got.1 += seconds;
                got.2 = got.2.max(seconds);
            }
            // (at most COUNTS_MAX names a minute: op names come from the peer)
            None if room => {
                counts.counts.push((key, (1, seconds, seconds)))
            }
            None => {}
        }
    }

    fn flush_counts(&self) {
        let now = crate::state::now();
        let (mut counts, since) = {
            let mut c = self.counts.lock().unwrap();
            let since = std::mem::replace(&mut c.since, now);
            (std::mem::take(&mut c.counts), since)
        };
        // (the server lock's waits and holds, by place: crate::ownwatch's)
        counts.extend(
            crate::ownwatch::take_lock_times()
                .into_iter()
                .map(|(k, n, v)| ((k, n), v)),
        );
        if counts.is_empty() || !self.inner.lock().unwrap().on {
            return;
        }
        let row = json!({"at": round(now, 3), "from": round(since, 3), "counts": counts.iter().map(|((k, n), (c, s, m))| {
            json!({"kind": k, "name": n, "count": c, "seconds": round(*s, 6), "max": round(*m, 6)})
        }).collect::<Vec<_>>(), "app": "host"});
        let _ = self.write("counters", vec![row]);
    }

    // ---- day files

    fn write(&self, kind: &str, mut rows: Vec<Value>) -> std::io::Result<()> {
        for r in &mut rows {
            if r.get("wire").is_none() {
                for (k, v) in &self.ver {
                    r[k] = v.clone();
                }
            }
        }
        let mut by_day: Vec<(String, Vec<u8>)> = Vec::new();
        for r in &rows {
            let day = day_of(r["at"].as_f64().unwrap_or(0.0));
            let mut line = compact(r);
            line.push(b'\n');
            match by_day.iter_mut().find(|(d, _)| *d == day) {
                Some((_, b)) => b.extend(line),
                None => by_day.push((day, line)),
            }
        }
        let folder = self.dir.join(kind);
        mkdirs(&folder)?;
        let _held = self.write_lock.lock().unwrap();
        for (day, bytes) in by_day {
            let path = folder.join(format!("{day}.jsonl"));
            let mut f = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&path)
                .map_err(|e| crate::state::os_error(e, &path))?;
            f.write_all(&bytes)?;
        }
        let today = local_date(crate::state::now());
        let mut inner = self.inner.lock().unwrap();
        if inner.pruned != Some(today) {
            inner.pruned = Some(today);
            drop(inner);
            self.prune(today);
        }
        Ok(())
    }

    /// (write_lock held) Day files older than they're kept, gone; old samples and counts rolled up.
    fn prune(&self, today: jiff::civil::Date) {
        let age_of = |name: &str| -> Option<i32> {
            let day: jiff::civil::Date =
                name.strip_suffix(".jsonl").unwrap_or(name).parse().ok()?;
            Some((today - day).get_days())
        };
        for kind in ["metrics", "counters", "memory"] {
            let Ok(dir) = fs::read_dir(self.dir.join(kind)) else {
                continue;
            };
            let mut names: Vec<String> = dir
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            for name in names {
                let Some(age) = age_of(&name) else { continue };
                let span = if kind == "memory" {
                    if age > HOUR_AFTER_DAYS {
                        MEMORY_SPANS.1
                    } else if age > MINUTE_AFTER_DAYS {
                        MEMORY_SPANS.0
                    } else {
                        0
                    }
                } else if age > HOUR_AFTER_DAYS {
                    3600
                } else if age > MINUTE_AFTER_DAYS && kind == "metrics" {
                    60
                } else {
                    0
                };
                if span != 0
                    && let Err(e) = roll_file(&self.dir.join(kind).join(&name), kind, span)
                {
                    eprintln!(
                        "baude-server: telemetry: {name} not rolled up: {}",
                        crate::state::os_text(&e, None)
                    );
                }
            }
        }
        for (kind, days) in KEEP_DAYS {
            let Ok(dir) = fs::read_dir(self.dir.join(kind)) else {
                continue;
            };
            for e in dir.filter_map(Result::ok) {
                let name = e.file_name().to_string_lossy().into_owned();
                // (date.fromisoformat's days, a "YYYY-MM-DD.jsonl" only)
                if age_of(&name).is_some_and(|age| age > *days) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
    }

    // ---- sampling

    fn disks(&self, now: f64) -> Map<String, Value> {
        let mut out = machine::disk_space();
        out.insert("disk_read".into(), Value::Null);
        out.insert("disk_write".into(), Value::Null);
        if let Some((r, w)) = machine::disk_bytes() {
            let was = self.inner.lock().unwrap().disk_was.replace((now, r, w));
            if let Some((t, r0, w0)) = was
                && now - t > 0.0
                && now - t <= DISK_GAP_S
            {
                out.insert(
                    "disk_read".into(),
                    json!(
                        ((r as f64 - r0 as f64) / (now - t))
                            .round_ties_even()
                            .max(0.0) as i64
                    ),
                );
                out.insert(
                    "disk_write".into(),
                    json!(
                        ((w as f64 - w0 as f64) / (now - t))
                            .round_ties_even()
                            .max(0.0) as i64
                    ),
                );
            }
        }
        out
    }

    /// One sample of the machine and (procs) its processes (a TelemetrySample).
    fn sample(&self, procs: bool) -> Value {
        let mut row = Map::new();
        let found: Vec<(u32, String)> = if procs {
            let found: Vec<(u32, String)> = self
                .inner
                .lock()
                .unwrap()
                .found
                .iter()
                .filter(|(_, a)| PROCS.contains(&a.as_str()))
                .cloned()
                .collect();
            let mut pids: Vec<u32> = found.iter().map(|(p, _)| *p).collect();
            pids.sort_unstable();
            let cmds = machine::commands(&pids);
            found
                .into_iter()
                .filter(|(p, a)| {
                    cmds.get(p)
                        .is_some_and(|c| c.to_lowercase().contains(a.as_str()))
                })
                .collect()
        } else {
            vec![]
        };
        let now = crate::state::now();
        let mut procs_out = Vec::new();
        if procs {
            let pids: Vec<(u32, String)> = {
                let inner = self.inner.lock().unwrap();
                let mut all = found;
                for (p, a) in &inner.pids {
                    match all.iter_mut().find(|(q, _)| q == p) {
                        Some((_, b)) => *b = a.clone(),
                        None => all.push((*p, a.clone())),
                    }
                }
                all
            };
            let mut sorted: Vec<u32> = pids.iter().map(|(p, _)| *p).collect();
            sorted.sort_unstable();
            let stats = machine::proc_stats(&sorted);
            for (pid, app) in pids {
                let Some(&(cpu_s, rss)) = stats.get(&pid) else {
                    if app != "host" {
                        let gone = {
                            let mut inner = self.inner.lock().unwrap();
                            inner.pids.retain(|(p, _)| *p != pid);
                            inner.cpu.remove(&pid);
                            let had = inner.fronts.iter().any(|(p, _)| *p == pid);
                            inner.fronts.retain(|(p, _)| *p != pid);
                            had
                        };
                        if gone {
                            self.changed();
                        }
                    }
                    continue;
                };
                let before = self.inner.lock().unwrap().cpu.insert(pid, (now, cpu_s));
                let cpu = match before {
                    Some((t, c)) if now > t => {
                        json!(round((cpu_s - c).max(0.0) / (now - t) * 100.0, 1))
                    }
                    _ => Value::Null,
                };
                procs_out.push(json!({"app": app, "pid": pid, "cpu": cpu, "rss": rss}));
            }
        }
        row.insert("at".into(), json!(round(now, 3)));
        row.insert("load".into(), machine::load());
        row.extend(machine::memory());
        row.extend(self.disks(now));
        row.extend(machine::battery());
        if procs {
            row.insert("procs".into(), json!(procs_out));
        }
        Value::Object(row)
    }

    /// Nobody's at this machine: no input for AWAY_IDLE_S, or (where that can't be told) nothing told for as long and
    /// no chat in front.
    fn away(&self) -> bool {
        if let Some(idle) = machine::idle_seconds() {
            return idle > AWAY_IDLE_S;
        }
        let inner = self.inner.lock().unwrap();
        inner.fronts.is_empty() && inner.told_at.elapsed().as_secs_f64() > AWAY_IDLE_S
    }

    fn sampling(&self, wake: &Wake, on: bool) {
        if !on {
            while !wake.is_set() {
                let _ = self.write("metrics", vec![self.sample(false)]);
                wake.wait(MACHINE_S);
            }
            return;
        }
        let mut counted_at = Instant::now();
        let mut procs_at: Option<Instant> = None;
        let mut aimed = (crate::state::now() / ROTATE_S).floor() as i64;
        let pids = self.pids();
        let now = crate::state::now();
        for (pid, (cpu_s, _)) in machine::proc_stats(&pids) {
            self.inner
                .lock()
                .unwrap()
                .cpu
                .entry(pid)
                .or_insert((now, cpu_s));
        }
        loop {
            let away = self.away();
            if wake.wait(if away { AWAY_SAMPLE_S } else { SAMPLE_S }) {
                return;
            }
            if counted_at.elapsed().as_secs_f64() >= COUNTS_FLUSH_S {
                counted_at = Instant::now();
                self.flush_counts();
            }
            let profiling = self.inner.lock().unwrap().profiling;
            let turn = (crate::state::now() / ROTATE_S).floor() as i64;
            if profiling && turn != aimed {
                aimed = turn;
                if self.aim(crate::state::now()) {
                    self.changed();
                }
            }
            let with_procs = procs_at.is_none_or(|t| {
                t.elapsed().as_secs_f64() >= if away { AWAY_PROCS_S } else { PROCS_S }
            });
            if with_procs {
                procs_at = Some(Instant::now());
            }
            if let Err(e) = self.write("metrics", vec![self.sample(with_procs)]) {
                eprintln!(
                    "baude-server: telemetry: {}: {}",
                    crate::state::os_error_name(&e),
                    crate::state::os_text(&e, None)
                );
            }
        }
    }

    // ---- read back

    /// kind's rows from start to end, the earliest first, the latest limit of them.
    fn rows(&self, kind: &str, start: f64, end: f64, limit: usize) -> Vec<Value> {
        let mut out = Vec::new();
        let mut day = local_date(start.max(0.0));
        let last = local_date(end);
        let keep = kept_days(kind);
        if (last - day).get_days() > keep {
            day = last
                .checked_sub(jiff::Span::new().days(keep))
                .unwrap_or(day);
        }
        while day <= last {
            let path = self.dir.join(kind).join(format!("{day}.jsonl"));
            let lines: Vec<String> = if kind == "metrics" || kind == "memory" {
                tail_since(&path, start).unwrap_or_default()
            } else {
                fs::read_to_string(&path)
                    .map(|t| t.split_inclusive('\n').map(str::to_owned).collect())
                    .unwrap_or_default()
            };
            for line in lines {
                let Ok(r) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(at) = num(&r["at"]).filter(|_| r.is_object())
                    && start <= at
                    && at <= end
                {
                    out.push(r);
                }
            }
            let Ok(next) = day.tomorrow() else { break };
            day = next;
        }
        out.sort_by(|a, b| {
            a["at"]
                .as_f64()
                .partial_cmp(&b["at"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if limit > 0 && out.len() > limit {
            out.drain(..out.len() - limit);
        }
        out
    }

    /// What Baude kept before counts, in telemetry/YYYY-MM-DD.jsonl: (app, kind, name, count, seconds) each.
    fn legacy(&self, start: f64, end: f64) -> Vec<(String, &'static str, String, i64, f64)> {
        let mut out = Vec::new();
        let Ok(dir) = fs::read_dir(&self.dir) else {
            return out;
        };
        for e in dir.filter_map(Result::ok) {
            if !e.file_name().to_string_lossy().ends_with(".jsonl") {
                continue;
            }
            let Ok(text) = fs::read_to_string(e.path()) else {
                continue;
            };
            for line in text.lines() {
                let Ok(d) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(at) = num(&d["at"]).filter(|_| d.is_object()) else {
                    continue;
                };
                if !(start <= at && at <= end) || !has(APPS, &d["app"]) {
                    continue;
                }
                let app = d["app"].as_str().unwrap_or("").to_owned();
                for (p, v) in d["seconds"].as_object().into_iter().flatten() {
                    if let Some(v) = num(v) {
                        out.push((app.clone(), "screen", cut(p, NAME_MAX), 0, v));
                    }
                }
                for (u, v) in d["uses"].as_object().into_iter().flatten() {
                    if let Some(v) = int(v) {
                        out.push((app.clone(), "menu", cut(u, NAME_MAX), v, 0.0));
                    }
                }
            }
        }
        out
    }

    /// telemetry_read's answer (but op and req).
    pub(crate) fn read(
        &self,
        msg: &Value,
        host_id: &str,
        local_models: impl FnOnce() -> Value,
    ) -> Map<String, Value> {
        let now = crate::state::now();
        let start = num(&msg["from"]).unwrap_or(now - 86400.0);
        let end = num(&msg["to"]).unwrap_or_else(crate::state::now);
        let limit = int(&msg["limit"]).map_or(LIMIT, |l| l.clamp(1, 100_000) as usize);
        let what: Vec<&str> = list(&msg["what"])
            .iter()
            .filter_map(Value::as_str)
            .filter(|w| WHAT.contains(w))
            .collect();
        let has_lp = crate::deps::missing("line_profiler").is_none();
        self.inner.lock().unwrap().has_lp = has_lp;
        let mut out = Map::new();
        out.insert("host".into(), json!(host_id));
        out.insert("state".into(), self.state());
        let mut cut_short = Vec::new();
        for kind in [
            "events", "links", "metrics", "profiles", "counters", "memory",
        ] {
            if what.contains(&kind) {
                let mut rows = self.rows(kind, start, end, 0);
                if rows.len() > limit {
                    cut_short.push(kind);
                    rows.drain(..rows.len() - limit);
                }
                out.insert(kind.into(), json!(rows));
            }
        }
        if what.contains(&"usage") {
            out.insert("usage".into(), usage(&self.rows("events", start, end, 0)));
        }
        if what.contains(&"errors") {
            let mut errors = self.error_rows(start, end, 0);
            if errors.len() > limit {
                cut_short.push("errors");
                errors.truncate(limit);
            }
            out.insert("errors".into(), json!(errors));
        }
        if what.contains(&"local_models") {
            out.insert("local_models".into(), local_models());
        }
        if what.contains(&"counted") {
            let mut rows = counted(
                &self.rows("counters", start, end, 0),
                &self.legacy(start, end),
            );
            if rows.len() > limit {
                cut_short.push("counted");
                rows.truncate(limit);
            }
            out.insert("counted".into(), json!(rows));
        }
        if !cut_short.is_empty() {
            out.insert("truncated".into(), json!(cut_short));
        }
        out
    }
}

/// json.dumps(value, separators=(",", ":")) as bytes.
fn compact(value: &Value) -> Vec<u8> {
    baude_wire::py::write(
        value,
        baude_wire::py::Style {
            compact: true,
            ascii: true,
            ..Default::default()
        },
    )
    .into_bytes()
}

/// os.makedirs(path, mode=0o700, exist_ok=True)
fn mkdirs(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| crate::state::os_error(e, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema_enum(file: &str, path: &[&str]) -> Vec<String> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/types");
        let doc: Value =
            serde_json::from_str(&fs::read_to_string(dir.join(file)).unwrap()).unwrap();
        let mut v = &doc;
        for p in path {
            v = &v[*p];
        }
        list(v)
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect()
    }

    #[test]
    fn enums_are_the_wires() {
        let check = |ours: &[&str], file: &str, path: &[&str]| {
            assert_eq!(ours, schema_enum(file, path), "{file}")
        };
        check(
            APPS,
            "Telemetry.request.json",
            &["properties", "app", "enum"],
        );
        check(PROCS, "TelemetryProc.json", &["properties", "app", "enum"]);
        check(
            KINDS,
            "TelemetryEvent.json",
            &["properties", "kind", "enum"],
        );
        check(
            PROFILED,
            "TelemetryProfiling.json",
            &["properties", "app", "enum"],
        );
        check(
            WHAT,
            "TelemetryRead.request.json",
            &["properties", "what", "items", "enum"],
        );
        check(
            ERROR_APPS,
            "TelemetryError.json",
            &["properties", "app", "enum"],
        );
        check(
            ERROR_KINDS,
            "TelemetryError.json",
            &["properties", "kind", "enum"],
        );
        check(
            CRUMB_ACTIONS,
            "TelemetryCrumb.json",
            &["properties", "action", "enum"],
        );
        check(
            COUNT_KINDS,
            "TelemetryCount.json",
            &["properties", "kind", "enum"],
        );
        check(
            LINK_APPS,
            "TelemetryLink.json",
            &["properties", "app", "enum"],
        );
        check(
            LINK_KINDS,
            "TelemetryLink.json",
            &["properties", "kind", "enum"],
        );
    }

    #[test]
    fn usage_adds_up_turns() {
        let e = |at: f64, model: &str, turn: &str| {
            json!({"at": at, "app": "host", "kind": "turn_ended", "host": "h", "session": "s", "turn": turn,
                   "model": model, "tokens_input": 10, "tokens_out": 5})
        };
        let got = usage(&[
            e(100.0, "opus", "a"),
            e(200.0, "claude-opus-5-5", "b"),
            e(300.0, "claude-opus-5-5", "b"),
        ]);
        assert_eq!(got["models"][0]["model"], "claude-opus-5-5");
        assert_eq!(got["models"][0]["turns"], 2);
        assert_eq!(got["models"][0]["tokens"], 30);
    }

    #[test]
    fn events_kept_as_python_keeps_them() {
        let ver = version(&json!("abcdef1234567890"), &json!(57));
        let got = event_of(&json!({"at": 5, "kind": "chat_front", "host": "h", "session": "s", "seconds": 1.23456}), "baude", Some(&ver)).unwrap();
        assert_eq!(
            String::from_utf8(compact(&got)).unwrap(),
            r#"{"at":5.0,"app":"baude","kind":"chat_front","commit":"abcdef123456","wire":57,"host":"h","session":"s","seconds":1.235}"#
        );
        assert!(
            event_of(
                &json!({"at": 5, "kind": "chat_front", "host": "h"}),
                "baude",
                None
            )
            .is_none()
        );
    }

    #[test]
    fn families() {
        assert_eq!(family_of(&json!("claude-opus-5-5[1m]")), Some("opus"));
        assert_eq!(family_of(&json!("gpt-5")), None);
    }
}
