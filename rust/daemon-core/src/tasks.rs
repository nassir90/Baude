//! A Bot's tasks (baudelib/tasks.py, docs/tasks-design.md): scripts its host keeps and runs, by hand or as one of
//! their triggers fires (a schedule; a git push to a branch of a repo on the host, seen by polling its head), each run
//! given its form filled, its Bot asked over the wire when the script can't decide or fails (task_ask), and kept
//! with its log. Scripts stay Python (baudelib/script/baudetask.py): the daemon starts them.
//!
//! Kept in the Bot's folder (bot_dir), tasks/: tasks.json, scripts/<version>.<ext>, runs/<id>.json and runs/<id>.log
//! (JSON lines), the latest RUNS_KEPT of them, as Python keeps them, byte for byte.
//!
//! Concurrency: a run is a tokio task; its script's output read by two more. Python's threads waiting on Events
//! (an ask of a Bot, its turn, a chat's reports) are tasks looking at the state under the one lock every 0.25 s, as
//! Python's waits did.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, Weak},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::digest;
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    time::sleep,
};

use baude_wire::py;

use crate::{
    server::{Host, Server, error, refused, reply},
    sessions,
    state::{
        Session, bot_dir, expand, id, new_id, now, os_error_name, os_text, read_json, text, truthy,
        write_json_indented,
    },
    taskvars,
    wording::say,
};

const TASKS_MAX: usize = 50;
const FIELDS_MAX: usize = 30;
const TRIGGERS_MAX: usize = 10;
const SCRIPT_MAX: usize = 256 * 1024;
const RUNS_KEPT: usize = 100;
const RUNS_SHOWN: usize = 50;
const LOG_SHOWN: usize = 2000;
const INLINE_LISTED: usize = 20;
const PICTURES_KEPT: usize = 50;
const PICTURES_GIVEN: usize = 8;
const GIVEN_BYTES: u64 = 8 * 1024 * 1024;
const CHATS_KEPT: usize = 50;
const LOG_MAX: u64 = 4 * 1024 * 1024;
const TIMEOUT_S: i64 = 3600;
const TIMEOUT_MAX: i64 = 24 * 3600;
const LOG_ENDING: usize = 10;
const ENDING_MAX: usize = 1500;
const ASK_S: f64 = 7.0 * 24.0 * 3600.0;
const BUSY_SAID_S: f64 = 3600.0;
const RETELL_S: f64 = 5.0;
const GRACE: Duration = Duration::from_secs(5);
const MIN_EVERY: i64 = 5;
const MAX_EVERY: i64 = 60 * 24 * 31;
const POLL_S: i64 = 30;
const POLL_MIN: i64 = 10;
const POLL_MAX: i64 = 3600;
pub(crate) const INLINE: &str = "inline";
const STOP_ON_MAX: usize = 20;
const STOP_ON_LEN: usize = 500;
const STOP_ON_SEEN: usize = 2000;
const WATCHED: [&str; 3] = ["out", "err", "say"];
const SECRETS_MAX: usize = 50;
const SECRET_MIN: usize = 3;
const MASK: &str = "[secret]";
const MASKED: [&str; 5] = ["name", "inputs", "payload", "error", "stopped_on"];
const RUNTIMES: [&str; 3] = ["python", "shell", "bot"];
const FIELD_TYPES: [&str; 4] = ["text", "number", "bool", "choice"];
const PICTURE_MAX: usize = baude_wire::constants::IMAGE_BYTES_MAX as usize;
const VIDEO_MAX: usize = 20_000_000;
const TICK: Duration = Duration::from_millis(250);

const NOT_A_FIELD: &str = "a form field needs a name (letters, digits, _)";

/// What Baude's copy (schema/copy) says for key, with no arguments.
fn copy(key: &str) -> String {
    say(key, &[])
}

fn sender_name(name: &str) -> String {
    say("tasks.sender", &[("name", json!(name))])
}

fn not_as_asked(wrong: &str) -> String {
    say("tasks.not_as_asked", &[("wrong", json!(wrong))])
}

// ---------------------------------------------------------------------------------------------------- Python's ways

/// A value as Python's str() says it.
fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        other => py::py_str(other),
    }
}

/// A value as Python's str() says it (for other modules).
pub(crate) fn text_of(value: &Value) -> String {
    py_str(value)
}

fn py_repr(value: &Value) -> String {
    py::repr(value)
}

/// Python's int(value), or its error's text.
fn py_int(value: &Value) -> Result<i64, String> {
    match value {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| {
                n.as_f64()
                    .filter(|f| f.is_finite())
                    .map(|f| f.trunc() as i64)
            })
            .ok_or_else(|| "cannot convert float infinity to integer".to_owned()),
        Value::String(s) => {
            let t = s.trim().replace('_', "");
            t.parse::<i64>()
                .map_err(|_| format!("invalid literal for int() with base 10: {}", py_repr(value)))
        }
        Value::Null => Err(
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'"
                .to_owned(),
        ),
        Value::Array(_) => Err(
            "int() argument must be a string, a bytes-like object or a real number, not 'list'"
                .to_owned(),
        ),
        Value::Object(_) => Err(
            "int() argument must be a string, a bytes-like object or a real number, not 'dict'"
                .to_owned(),
        ),
    }
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// The last n characters of text.
fn tail(text: &str, n: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(n)).collect()
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn is_field_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

fn short_id(given: &Value) -> String {
    match id(given) {
        Some(given) if given != INLINE => given.to_owned(),
        _ => uuid::Uuid::new_v4().simple().to_string()[..12].to_owned(),
    }
}

pub(crate) fn version_of(script: &str) -> String {
    hex::encode(digest::digest(&digest::SHA256, script.as_bytes()).as_ref())[..12].to_owned()
}

fn dumps(value: &Value) -> String {
    py::dumps(value)
}

// ------------------------------------------------------------------------------------------------- time of day

/// The host's clock, as its times of day are: its zone's name and how far ahead of UTC it is now (seconds).
pub(crate) fn clock() -> Value {
    let (zone, offset) = local(now() as i64);
    json!({"zone": zone, "offset": offset})
}

fn local_tm(t: i64) -> libc::tm {
    let t = t as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    tm
}

/// (the zone's name, its offset in seconds) at t.
fn local(t: i64) -> (String, i64) {
    let tm = local_tm(t);
    let zone = if tm.tm_zone.is_null() {
        String::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(tm.tm_zone) }
            .to_string_lossy()
            .into_owned()
    };
    (zone, tm.tm_gmtoff as i64)
}

/// A local time's seconds since the epoch (mktime's).
fn local_time(year: i32, month: i32, day: i32, hour: i32, minute: i32) -> f64 {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year - 1900;
    tm.tm_mon = month;
    tm.tm_mday = day;
    tm.tm_hour = hour;
    tm.tm_min = minute;
    tm.tm_isdst = -1;
    unsafe { libc::mktime(&mut tm) as f64 }
}

/// When a schedule t fires next after after: every's from after; at's the next time of day it's on (local).
fn next_run(t: &Value, after: f64) -> f64 {
    if let Some(every) = t["every"].as_i64().filter(|e| *e != 0) {
        return after + (every * 60) as f64;
    }
    let at = t["at"].as_str().unwrap_or("09:00");
    let (hour, minute) = at.split_once(':').unwrap_or(("9", "0"));
    let (hour, minute): (i32, i32) = (hour.parse().unwrap_or(9), minute.parse().unwrap_or(0));
    let days: Vec<i64> = t["days"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    let day = local_tm(after.floor() as i64);
    for ahead in 0..8 {
        let when = local_time(
            day.tm_year + 1900,
            day.tm_mon,
            day.tm_mday + ahead,
            hour,
            minute,
        );
        let weekday = (local_tm(when as i64).tm_wday as i64 + 6) % 7;
        if days.contains(&weekday) && when > after {
            return when;
        }
    }
    after + 86400.0
}

/// A local time as isoformat(timespec="minutes") says it.
fn iso_minutes(t: f64) -> String {
    let tm = local_tm(t.floor() as i64);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

/// t in a zone offset seconds ahead of UTC, as strftime("%Y-%m-%d %H:%M:%S") says it.
fn at_offset(t: f64, offset: i64) -> String {
    let secs = t.floor() as i64 + offset;
    let days = secs.div_euclid(86400);
    let rest = secs.rem_euclid(86400);
    // (days since the epoch as a civil date: Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

// ------------------------------------------------------------------------------------------------- cleaning

fn number_of(text: &str) -> Result<Option<Value>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let b = text.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let whole = digits(&mut i);
    let mut frac = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        frac = digits(&mut i);
    }
    if whole == 0 && frac == 0 {
        return Err(());
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return Err(());
        }
    }
    if i != b.len() {
        return Err(());
    }
    let n: f64 = text.parse().map_err(|_| ())?;
    if !n.is_finite() {
        return Err(());
    }
    Ok(Some(if n.fract() == 0.0 && n.abs() < 9.2e18 {
        json!(n as i64)
    } else {
        json!(n)
    }))
}

/// value as field takes it, or its error.
fn coerce(field: &Value, value: &Value) -> Result<Value, String> {
    let name = field["name"].as_str().unwrap_or_default();
    match field["type"].as_str() {
        Some("number") => {
            if value.is_boolean() {
                return Err(format!("{name} is a number"));
            }
            let n = match value {
                Value::String(s) => number_of(s),
                other => number_of(&py_repr(other)),
            };
            match n {
                Ok(Some(n)) => Ok(n),
                _ => Err(format!("{name} is a number")),
            }
        }
        Some("bool") => {
            if let Some(b) = value.as_bool() {
                return Ok(json!(b));
            }
            let said = py_str(value).to_lowercase();
            if ["true", "yes", "1", "on"].contains(&said.as_str()) {
                Ok(json!(true))
            } else if ["false", "no", "0", "off", ""].contains(&said.as_str()) {
                Ok(json!(false))
            } else {
                Err(format!("{name} is true or false"))
            }
        }
        kind => {
            let value = match value {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                Value::Object(_) | Value::Array(_) => dumps(value),
                other => py_str(other),
            };
            if kind == Some("choice") {
                let choices: Vec<&str> = field["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                if !choices.contains(&value.as_str()) {
                    return Err(format!("{name} is one of {}", choices.join(", ")));
                }
            }
            Ok(json!(cut(&value, 20000)))
        }
    }
}

fn clean_field(f: &Value) -> Result<Value, String> {
    let Some(name) = f["name"].as_str().filter(|n| is_field_name(n)) else {
        return Err(NOT_A_FIELD.to_owned());
    };
    let kind = f["type"]
        .as_str()
        .filter(|t| FIELD_TYPES.contains(t))
        .unwrap_or("text");
    let mut out = json!({"name": name, "type": kind});
    if let Some(label) = f["label"].as_str().filter(|l| !l.trim().is_empty()) {
        out["label"] = json!(cut(&words(label), 80));
    }
    if kind == "choice" {
        let choices: Vec<Value> = f["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c.is_string() || c.is_number() || c.is_boolean())
            .map(|c| json!(cut(&py_str(c), 80)))
            .take(50)
            .collect();
        if choices.is_empty() {
            return Err(format!("{name}: a choice needs its choices"));
        }
        out["choices"] = json!(choices);
    }
    if !f["default"].is_null() {
        out["default"] = coerce(&out, &f["default"])?;
    }
    if truthy(&f["required"]) {
        out["required"] = json!(true);
    }
    Ok(out)
}

fn valid_branch(branch: &str) -> bool {
    (1..=200).contains(&branch.len())
        && branch
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c))
        && !branch.contains("..")
}

fn valid_at(at: &str) -> bool {
    let Some((h, m)) = at.split_once(':') else {
        return false;
    };
    let hour_ok = match h.len() {
        1 => h.as_bytes()[0].is_ascii_digit(),
        2 => {
            let (a, b) = (h.as_bytes()[0], h.as_bytes()[1]);
            (matches!(a, b'0' | b'1') && b.is_ascii_digit())
                || (a == b'2' && (b'0'..=b'3').contains(&b))
        }
        _ => false,
    };
    hour_ok
        && m.len() == 2
        && (b'0'..=b'5').contains(&m.as_bytes()[0])
        && m.as_bytes()[1].is_ascii_digit()
}

/// A trigger as it's given made one to keep (old: the same one as it was), or its error.
fn clean_trigger(t: &Value, old: Option<&Value>, fields: &[&str]) -> Result<Value, String> {
    let kind = t["kind"]
        .as_str()
        .filter(|k| matches!(*k, "schedule" | "git_push"));
    let (Some(kind), true) = (kind, t.is_object()) else {
        return Err("a trigger is a schedule or a git push".to_owned());
    };
    let old = old.filter(|o| o["kind"] == kind);
    let tid = old
        .and_then(|o| text(&o["id"]).map(str::to_owned))
        .unwrap_or_else(|| short_id(&t["id"]));
    let mut out = json!({"id": tid, "kind": kind});
    if kind == "schedule" {
        if !(t["every"].is_null() || t["every"] == "") {
            let every = py_int(&t["every"])?;
            if !(MIN_EVERY..=MAX_EVERY).contains(&every) {
                return Err(format!(
                    "every is in minutes, {MIN_EVERY} at least and a month at most"
                ));
            }
            out["every"] = json!(every);
        } else if truthy(&t["at"]) {
            let at = py_str(&t["at"]);
            if !valid_at(&at) {
                return Err("at is a time of day, HH:MM".to_owned());
            }
            let given = if t["days"].is_null() {
                json!([0, 1, 2, 3, 4, 5, 6])
            } else {
                t["days"].clone()
            };
            let mut days = BTreeSet::new();
            for d in given.as_array().into_iter().flatten() {
                let d = py_int(d)?;
                if (0..7).contains(&d) {
                    days.insert(d);
                }
            }
            if days.is_empty() {
                return Err("at needs a day to be on".to_owned());
            }
            let (h, m) = at.split_once(':').unwrap();
            out["at"] = json!(format!("{:02}:{m}", h.parse::<i64>().unwrap_or(0)));
            out["days"] = json!(days);
        } else {
            return Err(
                "a schedule runs every so many minutes (every), or at a time of day (at)"
                    .to_owned(),
            );
        }
        let get = |v: &Value, k: &str| v.get(k).cloned().unwrap_or(Value::Null);
        let same = old.is_some_and(|o| {
            ["every", "at", "days"]
                .iter()
                .all(|k| get(o, k) == get(&out, k))
        });
        out["next"] = match old {
            Some(o) if same && truthy(&o["next"]) => o["next"].clone(),
            _ => json!(next_run(&out, now())),
        };
    } else {
        let repo = expand(
            t["repo"]
                .as_str()
                .map_or_else(
                    || {
                        if truthy(&t["repo"]) {
                            py_str(&t["repo"])
                        } else {
                            String::new()
                        }
                    },
                    str::to_owned,
                )
                .trim(),
        )
        .to_string_lossy()
        .into_owned();
        if repo.is_empty() || !repo.starts_with('/') {
            return Err("a git push trigger needs a repo: a folder on the host".to_owned());
        }
        let branch = if truthy(&t["branch"]) {
            py_str(&t["branch"]).trim().to_owned()
        } else {
            "main".to_owned()
        };
        if !valid_branch(&branch) {
            return Err("not a branch's name".to_owned());
        }
        out["repo"] = json!(repo);
        out["branch"] = json!(branch);
        let poll = if truthy(&t["poll_s"]) {
            py_int(&t["poll_s"])?
        } else {
            POLL_S
        };
        out["poll_s"] = json!(poll.clamp(POLL_MIN, POLL_MAX));
        if let Some(o) = old
            && o["repo"] == out["repo"]
            && o["branch"] == out["branch"]
            && truthy(&o["seen"])
        {
            out["seen"] = o["seen"].clone();
        }
    }
    let mut fills = Map::new();
    for (k, v) in t["fills"].as_object().into_iter().flatten() {
        if fields.contains(&k.as_str())
            && let Some(v) = text(v)
        {
            fills.insert(k.clone(), json!(cut(v, 80)));
        }
    }
    if !fills.is_empty() {
        out["fills"] = Value::Object(fills);
    }
    if let Some(o) = old
        && truthy(&o["fired"])
    {
        out["fired"] = o["fired"].clone();
    }
    Ok(out)
}

/// stop_on as given (a text, or a list of them) as it's kept, or its error.
fn clean_stop_on(given: &Value) -> Result<Vec<String>, String> {
    if given.is_null() {
        return Ok(Vec::new());
    }
    let list = if given.is_string() {
        vec![given.clone()]
    } else {
        given
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![Value::Null; STOP_ON_MAX + 1])
    };
    let ok = list.len() <= STOP_ON_MAX
        && list.iter().all(|p| {
            p.as_str()
                .is_some_and(|p| !p.is_empty() && p.chars().count() <= STOP_ON_LEN)
        });
    if !ok {
        return Err(say(
            "host_errors.stop_on_list",
            &[("n", json!(STOP_ON_MAX)), ("chars", json!(STOP_ON_LEN))],
        ));
    }
    let mut out: Vec<String> = Vec::new();
    for p in list {
        let p = p.as_str().unwrap().to_owned();
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Ok(out)
}

/// (task as it's kept, its script if one was given) for a task as it's given (old: the same one as it was).
fn clean(task: &Value, old: Option<&Value>) -> Result<(Value, Option<String>), String> {
    if !task.is_object() {
        return Err("a task is {name, runtime, script}".to_owned());
    }
    let oldv = old.cloned().unwrap_or_else(|| json!({}));
    let runtime = text(&task["runtime"])
        .or(text(&oldv["runtime"]))
        .unwrap_or("python")
        .to_owned();
    if !RUNTIMES.contains(&runtime.as_str()) {
        return Err("a task's runtime is python, shell or bot".to_owned());
    }
    let script = match &task["script"] {
        Value::Null => {
            if old.is_none() {
                return Err("a task needs a script".to_owned());
            }
            None
        }
        Value::String(s) if !s.trim().is_empty() => {
            if s.len() > SCRIPT_MAX {
                return Err("its script is too long".to_owned());
            }
            Some(s.clone())
        }
        _ => return Err("a task needs a script".to_owned()),
    };
    let form = task["form"]
        .as_array()
        .into_iter()
        .flatten()
        .take(FIELDS_MAX)
        .map(clean_field)
        .collect::<Result<Vec<_>, _>>()?;
    let names: BTreeSet<&str> = form.iter().filter_map(|f| f["name"].as_str()).collect();
    if names.len() != form.len() {
        return Err("two form fields have one name".to_owned());
    }
    let names: Vec<&str> = names.into_iter().collect();
    let olds: Vec<&Value> = oldv["triggers"].as_array().into_iter().flatten().collect();
    let triggers = task["triggers"]
        .as_array()
        .into_iter()
        .flatten()
        .take(TRIGGERS_MAX)
        .map(|t| {
            let old = t
                .is_object()
                .then(|| olds.iter().find(|o| o["id"] == t["id"]).copied())
                .flatten();
            clean_trigger(t, old, &names)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let variables = if task["variables"].is_null() {
        oldv["variables"].as_array().cloned().unwrap_or_default()
    } else {
        taskvars::clean_variables(&task["variables"])?
    };
    let bindings = taskvars::clean_bindings(
        if task["bindings"].is_null() {
            &oldv["bindings"]
        } else {
            &task["bindings"]
        },
        &variables,
    );
    let given_name = if truthy(&task["name"]) {
        cut(&words(&py_str(&task["name"])), 80)
    } else {
        String::new()
    };
    let name = if !given_name.is_empty() {
        given_name
    } else if let Some(script) = &script {
        cut(script.trim().lines().next().unwrap_or_default(), 40)
    } else {
        text(&oldv["name"]).unwrap_or_default().to_owned()
    };
    let name = if name.is_empty() {
        "Task".to_owned()
    } else {
        name
    };
    let tid = text(&oldv["id"])
        .map(str::to_owned)
        .unwrap_or_else(|| short_id(&task["id"]));
    let version = match &script {
        Some(s) => version_of(s),
        None => py_str(&oldv["version"]),
    };
    let notify_failure = if let Some(v) = task.get("notify_failure") {
        truthy(v)
    } else if let Some(v) = task.get("fallback") {
        truthy(v)
    } else {
        oldv.get("notify_failure").is_none_or(truthy)
    };
    let notify_exit = task
        .get("notify_exit")
        .or(oldv.get("notify_exit"))
        .is_some_and(truthy);
    let timeout = if truthy(&task["timeout_s"]) {
        py_int(&task["timeout_s"])?
    } else if truthy(&oldv["timeout_s"]) {
        py_int(&oldv["timeout_s"])?
    } else {
        TIMEOUT_S
    };
    let mut out = json!({"id": tid, "name": name, "runtime": runtime, "version": version, "form": form,
        "triggers": triggers, "variables": variables, "bindings": bindings, "notify_failure": notify_failure,
        "notify_exit": notify_exit, "timeout_s": timeout.clamp(10, TIMEOUT_MAX), "paused": truthy(&task["paused"])});
    let stop_on = if let Some(v) = task.get("stop_on") {
        json!(clean_stop_on(v)?)
    } else {
        oldv["stop_on"].clone()
    };
    if truthy(&stop_on) {
        out["stop_on"] = stop_on;
    }
    if oldv["paused"] == true && out["paused"] == false {
        let at = now();
        for t in out["triggers"].as_array_mut().unwrap() {
            if t["kind"] == "schedule" {
                t["next"] = json!(next_run(t, at));
            }
        }
    }
    Ok((out, script))
}

/// value (text, or a form's values) with each of secrets in it masked, the longest first.
fn masked(value: &Value, secrets: &[String]) -> Value {
    if secrets.is_empty() {
        return value.clone();
    }
    match value {
        Value::String(s) => json!(mask_text(s, secrets)),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), masked(v, secrets)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(|v| masked(v, secrets)).collect()),
        other => other.clone(),
    }
}

fn mask_text(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_owned();
    for s in secrets {
        out = out.replace(s.as_str(), MASK);
    }
    out
}

/// A script run once (run_task's script) as a task that isn't kept.
fn inline(given: &Value, waited: bool) -> Result<(Value, Option<String>), String> {
    let mut asked = Map::new();
    for k in ["runtime", "script", "timeout_s", "stop_on"] {
        asked.insert(k.to_owned(), given.get(k).cloned().unwrap_or(Value::Null));
    }
    asked.insert(
        "name".to_owned(),
        if truthy(&given["name"]) {
            given["name"].clone()
        } else {
            json!(copy("tasks.inline_name"))
        },
    );
    let (mut task, script) = clean(&Value::Object(asked), None)?;
    task["id"] = json!(INLINE);
    task["notify_failure"] = json!(false);
    task["notify_exit"] = json!(!waited);
    Ok((task, script))
}

/// An inline run's inputs: each named as a form field is, a text, number or true or false as given, else JSON.
fn loose(given: &Value) -> Value {
    let mut out = Map::new();
    for (k, v) in given.as_object().into_iter().flatten().take(FIELDS_MAX) {
        if is_field_name(k) {
            out.insert(
                k.clone(),
                if v.is_string() || v.is_number() || v.is_boolean() {
                    v.clone()
                } else {
                    json!(cut(&dumps(v), 20000))
                },
            );
        }
    }
    Value::Object(out)
}

/// (inputs, what's missing) for a run of task.
fn fill(
    task: &Value,
    payload: &Value,
    fills: &Value,
    given: &Value,
) -> Result<(Value, Vec<String>), String> {
    let mut out = Map::new();
    let mut missing = Vec::new();
    for f in task["form"].as_array().into_iter().flatten() {
        let name = f["name"].as_str().unwrap_or_default();
        if let Some(v) = given.get(name) {
            out.insert(name.to_owned(), coerce(f, v)?);
        } else if let Some(v) = fills[name].as_str().and_then(|k| payload.get(k)) {
            out.insert(name.to_owned(), coerce(f, v)?);
        } else if let Some(v) = payload.get(name) {
            out.insert(name.to_owned(), coerce(f, v)?);
        } else if let Some(d) = f.get("default") {
            out.insert(name.to_owned(), d.clone());
        } else if truthy(&f["required"]) {
            missing.push(text(&f["label"]).unwrap_or(name).to_owned());
        } else {
            out.insert(
                name.to_owned(),
                if f["type"] == "bool" {
                    json!(false)
                } else {
                    json!("")
                },
            );
        }
    }
    Ok((Value::Object(out), missing))
}

/// (values, None) from an answer to an ask with a form, or (None, what's wrong).
fn answered(got: &Value, form: &[Value]) -> (Option<Value>, Option<String>) {
    let got = match got {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| got.clone()),
        other => other.clone(),
    };
    let Some(map) = got.as_object() else {
        return (
            None,
            Some("the answer isn't an object of the form's fields".to_owned()),
        );
    };
    let mut values = Map::new();
    let mut wrong = Vec::new();
    for f in form {
        let name = f["name"].as_str().unwrap_or_default();
        let Some(v) = map.get(name) else {
            if truthy(&f["required"]) {
                wrong.push(format!("{name} is missing"));
            }
            continue;
        };
        match coerce(f, v) {
            Ok(v) => {
                let empty = v == "";
                values.insert(name.to_owned(), v);
                if truthy(&f["required"]) && empty {
                    wrong.push(format!("{name} is required: it can't be empty"));
                }
            }
            Err(e) => wrong.push(e),
        }
    }
    for k in map.keys() {
        if !form.iter().any(|f| f["name"] == *k) {
            wrong.push(format!("{k} isn't one of the form's fields"));
        }
    }
    if wrong.is_empty() {
        (Some(Value::Object(values)), None)
    } else {
        (None, Some(wrong.join("; ")))
    }
}

/// answered for a Bot with no answer_task tool: the JSON object in what it said.
fn in_reply(text: &str, form: &[Value]) -> (Option<Value>, Option<String>) {
    let (start, end) = (text.find('{'), text.rfind('}'));
    let got = match (start, end) {
        (Some(s), Some(e)) if s < e => serde_json::from_str::<Value>(&text[s..=e]).ok(),
        _ => None,
    };
    match got {
        Some(got) if got.is_object() => answered(&got, form),
        _ => (None, Some("the answer has no JSON object".to_owned())),
    }
}

fn field_said(f: &Value) -> String {
    let kind = match f["type"].as_str() {
        Some("choice") => format!(
            "one of {}",
            f["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .map(dumps)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Some("number") => "a number".to_owned(),
        Some("bool") => "true or false".to_owned(),
        _ => "text".to_owned(),
    };
    let mut out = format!("- {}: {kind}", f["name"].as_str().unwrap_or_default());
    if let Some(label) = text(&f["label"]) {
        out.push_str(&format!(" ({label})"));
    }
    if truthy(&f["required"]) {
        out.push_str(" (required)");
    }
    out
}

/// How an ask's to be answered, said to its Bot.
fn form_said(form: &[Value], tool: bool) -> String {
    let fields = form.iter().map(field_said).collect::<Vec<_>>().join("\n");
    if !tool {
        return format!("{}\n{fields}", copy("tasks.answer_json"));
    }
    if form.is_empty() {
        return copy("tasks.answer_with_text");
    }
    format!("{}\n{fields}", copy("tasks.answer_with"))
}

/// (a task, its script) for a routine as it was kept (a Bot's prompt on a schedule).
fn from_routine(r: &Value) -> (Value, String) {
    let tid = match id(&r["id"]) {
        Some(tid) => tid.to_owned(),
        None => {
            let sorted = sort_keys(r);
            hex::encode(digest::digest(&digest::SHA256, dumps(&sorted).as_bytes()).as_ref())[..12]
                .to_owned()
        }
    };
    let mut trigger =
        json!({"id": format!("{}-s", cut(&tid, 10)), "kind": "schedule", "next": r["next"]});
    if truthy(&r["every"]) {
        trigger["every"] = r["every"].clone();
    } else {
        trigger["at"] = if truthy(&r["at"]) {
            r["at"].clone()
        } else {
            json!("09:00")
        };
        trigger["days"] = if truthy(&r["days"]) {
            r["days"].clone()
        } else {
            json!([0, 1, 2, 3, 4, 5, 6])
        };
    }
    if trigger["next"].is_null() {
        trigger["next"] = json!(next_run(&trigger, now()));
    }
    let prompt = if r["prompt"].is_null() {
        String::new()
    } else {
        py_str(&r["prompt"])
    };
    (
        json!({"id": tid, "name": if truthy(&r["name"]) { r["name"].clone() } else { json!("Task") },
            "runtime": "bot", "version": version_of(&prompt), "form": [], "triggers": [trigger],
            "notify_failure": false, "notify_exit": false, "timeout_s": TIMEOUT_S, "paused": truthy(&r["paused"])}),
        prompt,
    )
}

fn sort_keys(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|k| (k.clone(), sort_keys(&map[k])))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sort_keys).collect()),
        other => other.clone(),
    }
}

fn git(repo: &str, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| os_text(&e, Some(Path::new("git"))))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        })
        .trim()
        .to_owned();
        return Err(said
            .lines()
            .last()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("git {} failed", args[0])));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// (a git push trigger's) (the branch's head now, its payload if it's moved since it was seen).
fn pushed(t: &Value) -> Result<(String, Option<Value>), String> {
    let repo = t["repo"].as_str().unwrap_or_default();
    let branch = t["branch"].as_str().unwrap_or_default();
    let head = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
    )?;
    if !truthy(&t["seen"]) || t["seen"] == head.as_str() {
        return Ok((head, None));
    }
    let said = git(repo, &["log", "-1", "--format=%an%x00%s", &head])?;
    let (author, message) = said.split_once('\0').unwrap_or((&said, ""));
    let payload = json!({"repo": repo, "branch": branch, "before": t["seen"], "after": head, "commit": head,
        "author": author, "message": message});
    Ok((head, Some(payload)))
}

/// What a python or shell task's script is run with (its path after it); a bot task's is a turn.
fn runner(server: &mut Server, task: &Value) -> Vec<String> {
    match task["runtime"].as_str() {
        Some("python") => vec![python_of(server), "-u".to_owned()],
        Some("shell") => vec!["/bin/sh".to_owned()],
        _ => Vec::new(),
    }
}

/// The Python a task's script runs on: python3 on PATH, as that Python says its own path (sys.executable).
pub(crate) fn python_of(server: &mut Server) -> String {
    if let Some(p) = &server.tasks.python {
        return p.clone();
    }
    let found = std::env::var("BAUDE_PYTHON")
        .ok()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| {
            std::process::Command::new("python3")
                .args(["-c", "import sys; print(sys.executable)"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "python3".to_owned())
        });
    server.tasks.python = Some(found.clone());
    found
}

/// shlex.join's quoting of one word.
fn quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&c))
    {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\"'\"'"))
}

/// What a message to a run's Bot starts with: the task failed, finished or asks, then a table of the run.
fn asked_head(name: &str, tid: &str, run: &Value, error: &str) -> String {
    let offset = run["offset"].as_i64().unwrap_or(0);
    let (started, ended) = (&run["started"], &run["ended"]);
    let seconds = if truthy(ended) {
        run["seconds"].as_f64()
    } else if truthy(started) {
        started.as_f64().map(|s| now() - s)
    } else {
        None
    };
    let at = |t: &Value| -> Value {
        if truthy(t) {
            json!(at_offset(t.as_f64().unwrap_or(0.0), offset))
        } else {
            t.clone()
        }
    };
    let rows = [
        (copy("tasks.asked_task"), json!(tid)),
        (copy("tasks.asked_run"), run["id"].clone()),
        (copy("tasks.asked_started"), at(started)),
        (copy("tasks.asked_ended"), at(ended)),
        (
            copy("tasks.asked_duration"),
            seconds.map_or(Value::Null, |s| {
                json!(say(
                    "tasks.asked_seconds",
                    &[("seconds", py::float((s * 10.0).round() / 10.0))]
                ))
            }),
        ),
        (copy("tasks.asked_version"), run["version"].clone()),
        (copy("tasks.asked_command"), run["command"].clone()),
        (copy("tasks.asked_exit"), run["exit"].clone()),
    ];
    let lines: Vec<String> = rows
        .iter()
        .filter(|(_, v)| !v.is_null() && *v != false && *v != "")
        .map(|(k, v)| {
            format!(
                "| {k} | {} |",
                py_str(v).replace('|', "\\|").replace('\n', " ")
            )
        })
        .collect();
    let kind = match error {
        "done" => "done",
        "" => "ask",
        _ => "error",
    };
    let head = say(
        "tasks.asked",
        &[("name", json!(name)), ("error", json!(kind))],
    );
    let mut out = vec![
        head,
        String::new(),
        lines[0].clone(),
        "|---|---|".to_owned(),
    ];
    out.extend(lines[1..].iter().cloned());
    out.join("\n")
}

/// A run's script's process group, left running by a host that was killed as it ran: killed, if it's still that
/// run's (one of its processes runs the run's script).
fn reap(run: &Value, folder: &Path) {
    let Some(pgid) = run["pgid"].as_i64().filter(|p| *p > 1) else {
        return;
    };
    let mark = format!(
        "{}.",
        folder
            .join("scripts")
            .join(py_str(&run["version"]))
            .display()
    );
    let Ok(out) = std::process::Command::new("ps")
        .args(["-A", "-o", "pgid=,command="])
        .output()
    else {
        return;
    };
    let listed = String::from_utf8_lossy(&out.stdout);
    if listed.lines().any(|line| {
        line.split_whitespace().next() == Some(&pgid.to_string()) && line.contains(&mark)
    }) {
        unsafe { libc::killpg(pgid as i32, libc::SIGKILL) };
    }
}

// ------------------------------------------------------------------------------------------------------ pictures

fn mime_of(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else if data.len() >= 12 && &data[4..8] == b"ftyp" {
        Some("video/mp4")
    } else {
        None
    }
}

fn picture_name_ok(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 100
        && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(c))
}

/// A picture given ({name, mime?, data}), checked: (its listing, its bytes), or why it can't be shown.
fn picture(p: &Value) -> Result<(Value, Vec<u8>), String> {
    let name = p["name"].as_str().filter(|n| picture_name_ok(n));
    let Some(name) = name else {
        return Err(say(
            "inbox.bad_name",
            &[("name", json!(py_str(&p["name"])))],
        ));
    };
    let bad = || say("inbox.bad_picture", &[("name", json!(name))]);
    let given = match &p["data"] {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => return Err(bad()),
    };
    let data = STANDARD.decode(given.as_bytes()).map_err(|_| bad())?;
    let mime = mime_of(&data).ok_or_else(bad)?;
    let limit = if mime == "video/mp4" {
        VIDEO_MAX
    } else {
        PICTURE_MAX
    };
    if data.len() > limit {
        return Err(say(
            "inbox.too_big",
            &[("name", json!(name)), ("max", json!(limit))],
        ));
    }
    let size = imagesize::blob_size(&data).ok();
    Ok((
        json!({"name": name, "mime": mime, "size": data.len(), "width": size.map(|s| s.width),
            "height": size.map(|s| s.height)}),
        data,
    ))
}

// --------------------------------------------------------------------------------------------------------- Store

/// One Bot's tasks, as they're kept in its folder (folder: <bot_dir>/tasks).
pub(crate) struct Store {
    pub folder: PathBuf,
    pub tasks: Vec<Value>,
    pub runs: Map<String, Value>,
    secrets: BTreeMap<String, Vec<String>>,
}

impl Store {
    fn open(folder: PathBuf) -> Self {
        let kept = read_json(&folder.join("tasks.json")).unwrap_or(Value::Null);
        let mut tasks: Vec<Value> = kept["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t.is_object() && truthy(&t["id"]))
            .cloned()
            .collect();
        for t in &mut tasks {
            let map = t.as_object_mut().unwrap();
            if let Some(fallback) = map.shift_remove("fallback") {
                map.insert("notify_failure".to_owned(), json!(truthy(&fallback)));
            }
            map.entry("notify_failure").or_insert(json!(true));
            map.entry("notify_exit").or_insert(json!(false));
        }
        let mut runs = Map::new();
        let dir = folder.join("runs");
        let mut names: Vec<String> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for n in names.iter().filter(|n| n.ends_with(".json")) {
            let Some(mut r) = read_json(&dir.join(n)).filter(|r| truthy(&r["id"])) else {
                continue;
            };
            if matches!(r["status"].as_str(), Some("running" | "asking")) {
                reap(&r, &folder);
                r["status"] = json!("stopped");
                if !truthy(&r["ended"]) {
                    r["ended"] = r["started"].clone();
                }
                if !truthy(&r["error"]) {
                    r["error"] = json!(copy("tasks.host_stopped"));
                }
            }
            r.as_object_mut().unwrap().shift_remove("dry");
            runs.insert(py_str(&r["id"]), r);
        }
        Self {
            folder,
            tasks,
            runs,
            secrets: BTreeMap::new(),
        }
    }

    fn save(&self) {
        let _ = write_json_indented(
            &self.folder.join("tasks.json"),
            &json!({"tasks": self.tasks}),
        );
    }

    fn find(&self, tid: &Value) -> Option<usize> {
        self.tasks.iter().position(|t| t["id"] == *tid)
    }

    fn script_path(&self, task: &Value) -> PathBuf {
        let ext = match task["runtime"].as_str() {
            Some("python") => "py",
            Some("shell") => "sh",
            _ => "md",
        };
        self.folder
            .join("scripts")
            .join(format!("{}.{ext}", py_str(&task["version"])))
    }

    fn put_script(&self, task: &Value, script: &str) -> io::Result<()> {
        let path = self.script_path(task);
        if !path.exists() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.parent().unwrap())?;
            crate::state::write_strict(&path, script.as_bytes(), None)?;
        }
        Ok(())
    }

    fn script(&self, task: &Value) -> String {
        fs::read_to_string(self.script_path(task)).unwrap_or_default()
    }

    fn latest(&self, tid: Option<&str>, limit: usize) -> Vec<Value> {
        let mut runs: Vec<&Value> = self
            .runs
            .values()
            .filter(|r| tid.is_none_or(|t| r["task"] == t))
            .collect();
        runs.sort_by(|a, b| {
            b["started"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&a["started"].as_f64().unwrap_or(0.0))
        });
        runs.into_iter().take(limit).cloned().collect()
    }

    fn put_run(&mut self, run: Value) {
        let rid = py_str(&run["id"]);
        let mut run = run;
        if self.secrets.get(&rid).is_some_and(|s| !s.is_empty()) {
            for k in MASKED {
                if !run[k].is_null() {
                    run[k] = self.mask(&rid, &run[k]);
                }
            }
        }
        let _ = write_json_indented(&self.folder.join("runs").join(format!("{rid}.json")), &run);
        let task = run["task"].clone();
        self.runs.insert(rid, run);
        let mut mine: Vec<&Value> = self.runs.values().filter(|r| r["task"] == task).collect();
        if mine.len() > RUNS_KEPT {
            mine.sort_by(|a, b| {
                a["started"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .total_cmp(&b["started"].as_f64().unwrap_or(0.0))
            });
            let over = mine.len() - RUNS_KEPT;
            let old: Vec<Value> = mine[..over]
                .iter()
                .filter(|r| !matches!(r["status"].as_str(), Some("running" | "asking")))
                .map(|r| (*r).clone())
                .collect();
            self.drop_runs(&old);
            if task == INLINE {
                self.sweep();
            }
        }
    }

    fn drop_runs(&mut self, runs: &[Value]) {
        for old in runs {
            let rid = py_str(&old["id"]);
            self.runs.shift_remove(&rid);
            self.secrets.remove(&rid);
            for ext in ["json", "log"] {
                let _ = fs::remove_file(self.folder.join("runs").join(format!("{rid}.{ext}")));
            }
            let _ = fs::remove_dir_all(self.pictures_dir(&rid));
        }
    }

    fn pictures_dir(&self, rid: &str) -> PathBuf {
        self.folder.join("runs").join(format!("{rid}.pictures"))
    }

    fn keep_pictures(&self, rid: &str, given: &Value) -> Result<Vec<Value>, String> {
        let folder = self.pictures_dir(rid);
        let mut have: BTreeSet<String> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let Some(given) = given
            .as_array()
            .filter(|g| have.len() + g.len() <= PICTURES_KEPT)
        else {
            return Err(say("tasks.pictures_max", &[("n", json!(PICTURES_KEPT))]));
        };
        let mut out = Vec::new();
        for p in given {
            let (mut listed, data) = picture(p)?;
            let original = listed["name"].as_str().unwrap().to_owned();
            if !listed["mime"]
                .as_str()
                .unwrap_or_default()
                .starts_with("image/")
            {
                return Err(say("inbox.bad_picture", &[("name", json!(original))]));
            }
            let (mut name, mut n) = (original.clone(), 1);
            while have.contains(&name) {
                n += 1;
                name = format!("{n}-{original}");
            }
            have.insert(name.clone());
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&folder)
                .map_err(|e| os_text(&e, Some(&folder)))?;
            crate::state::write_strict(&folder.join(&name), &data, None)
                .map_err(|e| os_text(&e, None))?;
            listed["name"] = json!(name);
            out.push(listed);
        }
        Ok(out)
    }

    fn pictures(&self, rid: &str) -> Vec<Value> {
        let listed: Vec<Value> = self
            .read_log(rid, LOG_SHOWN)
            .iter()
            .flat_map(|x| x["pictures"].as_array().cloned().unwrap_or_default())
            .collect();
        let listed = &listed[listed.len().saturating_sub(PICTURES_GIVEN)..];
        let mut out = Vec::new();
        let mut room = GIVEN_BYTES;
        for p in listed.iter().rev() {
            if p["size"].as_u64().unwrap_or(0) > room {
                break;
            }
            let Ok(data) = fs::read(
                self.pictures_dir(rid)
                    .join(p["name"].as_str().unwrap_or_default()),
            ) else {
                continue;
            };
            room = room.saturating_sub(data.len() as u64);
            out.push(json!({"name": p["name"], "mime": p["mime"], "data": STANDARD.encode(&data)}));
        }
        out.reverse();
        out
    }

    fn forget(&mut self, tid: &Value) {
        let old: Vec<Value> = self
            .runs
            .values()
            .filter(|r| {
                r["task"] == *tid && !matches!(r["status"].as_str(), Some("running" | "asking"))
            })
            .cloned()
            .collect();
        self.drop_runs(&old);
        self.sweep();
    }

    fn sweep(&self) {
        let mut used: BTreeSet<String> = self
            .tasks
            .iter()
            .map(|t| {
                self.script_path(t)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        used.extend(self.runs.values().map(|r| py_str(&r["version"])));
        let folder = self.folder.join("scripts");
        for e in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !used.contains(&n) && !used.contains(n.split('.').next().unwrap_or_default()) {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    fn keep_secret(&mut self, rid: &str, value: &Value) -> Result<bool, String> {
        let Some(value) = value
            .as_str()
            .filter(|v| v.trim().chars().count() >= SECRET_MIN)
        else {
            return Ok(false);
        };
        let mut parts = vec![value.to_owned()];
        parts.extend(
            value
                .lines()
                .filter(|l| l.trim().chars().count() >= SECRET_MIN)
                .map(str::to_owned),
        );
        let have = self.secrets.get(rid).cloned().unwrap_or_default();
        let mut new: Vec<String> = Vec::new();
        for p in parts {
            if !have.contains(&p) && !new.contains(&p) {
                new.push(p);
            }
        }
        if have.len() + new.len() > SECRETS_MAX {
            return Err(say("host_errors.secrets_max", &[("n", json!(SECRETS_MAX))]));
        }
        let mut all = [have, new].concat();
        all.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
        self.secrets.insert(rid.to_owned(), all);
        if let Some(run) = self.runs.get(rid).cloned() {
            self.put_run(run);
        }
        Ok(true)
    }

    fn mask_form(&self, rid: &str, form: &[Value]) -> Vec<Value> {
        if self.secrets.get(rid).is_none_or(Vec::is_empty) {
            return form.to_vec();
        }
        form.iter()
            .map(|f| match f.as_object() {
                Some(map) => Value::Object(
                    map.iter()
                        .map(|(k, v)| {
                            let v = if matches!(k.as_str(), "label" | "default" | "choices") {
                                self.mask(rid, v)
                            } else {
                                v.clone()
                            };
                            (k.clone(), v)
                        })
                        .collect(),
                ),
                None => f.clone(),
            })
            .collect()
    }

    pub fn mask(&self, rid: &str, value: &Value) -> Value {
        masked(value, self.secrets.get(rid).map_or(&[][..], Vec::as_slice))
    }

    fn mask_str(&self, rid: &str, text: &str) -> String {
        mask_text(text, self.secrets.get(rid).map_or(&[][..], Vec::as_slice))
    }

    fn log(&self, rid: &str, kind: &str, text: &str, more: &[(&str, Value)]) {
        let path = self.folder.join("runs").join(format!("{rid}.log"));
        if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
            return;
        }
        let mut line = json!({"at": round3(now()), "kind": kind, "text": cut(&self.mask_str(rid, text), 20000)});
        for (k, v) in more {
            if !v.is_null() {
                line[*k] = if *k == "values" {
                    self.mask(rid, v)
                } else {
                    v.clone()
                };
            }
        }
        let _ = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path.parent().unwrap());
        if let Ok(mut f) = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o666)
            .open(&path)
        {
            let _ = f.write_all(format!("{}\n", py::dumps_unicode(&line)).as_bytes());
        }
    }

    fn read_log(&self, rid: &str, limit: usize) -> Vec<Value> {
        let Ok(text) = fs::read_to_string(self.folder.join("runs").join(format!("{rid}.log")))
        else {
            return Vec::new();
        };
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        lines[lines.len().saturating_sub(limit)..]
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn update(&mut self, rid: &str, fields: &[(&str, Value)]) -> Value {
        let mut run = self.runs.get(rid).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in fields {
            if !v.is_null() || *k == "exit" {
                run[*k] = v.clone();
            }
        }
        self.put_run(run.clone());
        run
    }
}

// --------------------------------------------------------------------------------------------------------- Tasks

/// A run going: what it's held as.
struct Held {
    sid: String,
    task: String,
    name: String,
    pid: Option<u32>,
    started: f64,
    token: String,
    stop: Option<String>,
    by: Value,
    waited: bool,
    stop_on: Vec<String>,
    stopped_on: Option<Value>,
    asking: i64,
    asked_at: Option<Instant>,
    input_s: f64,
}

/// An ask of a Bot, waiting on its answer (or its turn's end).
struct Wait {
    run: String,
    name: String,
    done: bool,
    text: Option<String>,
    failed: bool,
    said: String,
    live: bool,
    tool: bool,
    form: Vec<Value>,
    answered: bool,
    values: Value,
    refused: Option<String>,
    queued: bool,
}

/// Every Bot's tasks on a host: read and set over the wire, run as they're asked for or due.
#[derive(Default)]
pub(crate) struct Tasks {
    pub host: Weak<Mutex<Server>>,
    pub socket: PathBuf,
    stores: BTreeMap<String, Store>,
    running: BTreeMap<String, Held>,
    waits: BTreeMap<u64, Wait>,
    waiting: BTreeMap<String, Vec<u64>>,
    next_wait: u64,
    polled: BTreeMap<(String, String), f64>,
    turns: BTreeSet<String>,
    tellers: BTreeSet<String>,
    lists: taskvars::Lists,
    warned: BTreeMap<(PathBuf, String), BTreeMap<String, String>>,
    checked: Option<Instant>,
    python: Option<String>,
}

/// What every listing says of a Bot's tasks (task_asks, task_runs), kept as they change.
static LISTED: Mutex<BTreeMap<String, (Value, Value)>> = Mutex::new(BTreeMap::new());

/// (task_asks, task_runs) of a chat, as its listing has them.
pub(crate) fn listed(sid: &str, bot: bool) -> (Value, Value) {
    if !bot {
        return (json!([]), json!([]));
    }
    LISTED
        .lock()
        .unwrap()
        .get(sid)
        .cloned()
        .unwrap_or_else(|| (json!([]), json!([])))
}

fn changed(server: &mut Server) {
    server.dirty = true;
    publish(&server.tasks);
}

fn publish(tasks: &Tasks) {
    let mut out: BTreeMap<String, (Value, Value)> = BTreeMap::new();
    let mut runs: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for (rid, r) in &tasks.running {
        runs.entry(&r.sid)
            .or_default()
            .push(json!({"run": rid, "task": r.task, "name": r.name,
            "started": r.started, "asking": r.asking > 0}));
    }
    for (sid, mut list) in runs {
        list.sort_by(|a, b| {
            a["started"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["started"].as_f64().unwrap_or(0.0))
        });
        out.entry(sid.to_owned())
            .or_insert((json!([]), json!([])))
            .1 = json!(list);
    }
    for (sid, keys) in &tasks.waiting {
        let asks: Vec<Value> = keys
            .iter()
            .filter_map(|k| tasks.waits.get(k))
            .filter(|w| w.live && !w.said.is_empty())
            .map(|w| json!(w.said))
            .collect();
        if !asks.is_empty() {
            out.entry(sid.clone()).or_insert((json!([]), json!([]))).0 = json!(asks);
        }
    }
    *LISTED.lock().unwrap() = out;
}

pub(crate) fn host_of(server: &Server) -> Option<Host> {
    server.tasks.host.upgrade()
}

/// The host's tasks started: what chats a task's run started had still to tell their Bots, told; the watch (due
/// triggers, kept reports) every second.
pub(crate) fn start(host: &Host, socket: &Path) {
    {
        let mut server = host.lock().unwrap();
        server.tasks.host = std::sync::Arc::downgrade(host);
        server.tasks.socket = crate::state::real(socket);
        resume_told(&mut server);
    }
    let host = host.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            let Ok(mut server) = host.lock() else { return };
            if server.stopped {
                return;
            }
            due(&mut server);
            crate::terminal::reap(&mut server);
        }
    });
}

/// The store of the Bot s, opened (its routines moved over first, if it has any), its folder as the Bot's is now.
fn store<'a>(tasks: &'a mut Tasks, dir: &Path, s: &mut Session) -> &'a mut Store {
    let sid = s.session_id().to_owned();
    let folder = bot_dir(dir, &s.meta).join("tasks");
    let st = tasks
        .stores
        .entry(sid.clone())
        .or_insert_with(|| Store::open(folder.clone()));
    if st.folder != folder {
        // (its Bot's folder moved: renamed)
        let old = std::mem::replace(&mut st.folder, folder.clone());
        let keys: Vec<_> = tasks
            .warned
            .keys()
            .filter(|k| k.0 == old)
            .cloned()
            .collect();
        for key in keys {
            let w = tasks.warned.remove(&key).unwrap();
            tasks.warned.insert((folder.clone(), key.1), w);
        }
    }
    let st = tasks.stores.get_mut(&sid).unwrap();
    if let Some(routines) = s.meta["routines"]
        .as_array()
        .filter(|r| !r.is_empty())
        .cloned()
    {
        for r in routines.iter().filter(|r| r.is_object()) {
            let (task, prompt) = from_routine(r);
            if st.find(&task["id"]).is_none() && st.tasks.len() < TASKS_MAX {
                let _ = st.put_script(&task, &prompt);
                st.tasks.push(task);
            }
        }
        st.save();
        s.meta.as_object_mut().unwrap().shift_remove("routines");
        let _ = s.save(dir);
        eprintln!("baude-server: routines of {sid} moved to tasks");
    }
    st
}

/// The store of the Bot sid (in the server's sessions), opened.
fn store_of<'a>(server: &'a mut Server, sid: &str) -> Option<&'a mut Store> {
    let Server {
        tasks,
        sessions,
        dir,
        ..
    } = server;
    let s = sessions.get_mut(sid)?;
    Some(store(tasks, dir, s))
}

fn shown(tasks: &Tasks, st: &Store, task: &Value, script: bool) -> Value {
    let tid = task["id"].as_str().unwrap_or_default();
    let last = st.latest(Some(tid), 1);
    let nexts: Vec<f64> = task["triggers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["kind"] == "schedule" && truthy(&t["next"]))
        .filter_map(|t| t["next"].as_f64())
        .collect();
    let mut out = task.clone();
    out["fallback"] = task["notify_failure"].clone();
    if let Some(warned) = tasks.warned.get(&(st.folder.clone(), tid.to_owned())) {
        let warned: Map<String, Value> = warned
            .iter()
            .filter(|(k, _)| task["bindings"].get(k.as_str()).is_some())
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        if !warned.is_empty() {
            out["warnings"] = Value::Object(warned);
        }
    }
    out["last"] = last.into_iter().next().unwrap_or(Value::Null);
    out["next"] = if truthy(&task["paused"]) || nexts.is_empty() {
        Value::Null
    } else {
        // (min of the floats as Python keeps them: an int where one was kept)
        task["triggers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["kind"] == "schedule" && truthy(&t["next"]))
            .min_by(|a, b| {
                a["next"]
                    .as_f64()
                    .unwrap()
                    .total_cmp(&b["next"].as_f64().unwrap())
            })
            .map(|t| t["next"].clone())
            .unwrap()
    };
    if script {
        out["script"] = json!(st.script(task));
    }
    out
}

fn listing(tasks: &Tasks, st: &Store, sid: &str, saved: Option<String>) -> Value {
    let mut out = json!({"session": sid, "tasks": st.tasks.iter().map(|t| shown(tasks, st, t, false)).collect::<Vec<_>>(),
        "inline": st.latest(Some(INLINE), INLINE_LISTED), "clock": clock()});
    if let Some(saved) = saved {
        out["saved"] = json!(saved);
    }
    out
}

/// Is an op one of a Bot's tasks' requests on a chat (handled here)?
pub(crate) fn takes(op: &str) -> bool {
    matches!(
        op,
        "tasks"
            | "task"
            | "run_task"
            | "task_run"
            | "task_stop"
            | "answer_task"
            | "task_bind"
            | "task_choices"
    )
}

/// Is a chat's task request a read (manage_read), not a write?
pub(crate) fn reads(msg: &Value) -> bool {
    match msg["op"].as_str() {
        Some("task" | "task_run" | "task_choices") => true,
        Some("tasks") => msg.get("set").is_none() && msg.get("delete").is_none(),
        _ => false,
    }
}

/// A Bot's tasks' request on its chat s (removed from the server's sessions as it's answered).
pub(crate) fn session_op(server: &mut Server, conn: u64, msg: &Value, s: &mut Session) -> Value {
    let op = msg["op"].as_str().unwrap_or_default();
    let result = match op {
        "task_bind" => bind(server, s, msg),
        "task_choices" => choices(server, conn, s, msg),
        "answer_task" => {
            if !truthy(&s.meta["bot"]) {
                Err(copy("host_errors.tasks_bot_only"))
            } else {
                answer(server, s, msg)
            }
        }
        _ => {
            let by = server
                .connections
                .get(&conn)
                .and_then(|c| c.origin.as_ref())
                .map(|o| json!({"id": o.member, "verified": o.verified}));
            task_op(server, s, msg, by.unwrap_or(Value::Null))
        }
    };
    match result {
        Ok((kind, fields)) => reply(msg, kind, fields),
        Err(e) => error(msg, e),
    }
}

/// tasks, task, run_task, task_run, task_stop for the Bot s.
fn task_op(
    server: &mut Server,
    s: &mut Session,
    msg: &Value,
    by: Value,
) -> Result<(&'static str, Value), String> {
    let op = msg["op"].as_str().unwrap_or_default();
    if !truthy(&s.meta["bot"]) {
        return Err(copy("host_errors.tasks_bot_only"));
    }
    let sid = s.session_id().to_owned();
    let dir = server.dir.clone();
    store(&mut server.tasks, &dir, s);
    match op {
        "tasks" => {
            let mut saved = None;
            if msg.get("set").is_some() || msg.get("delete").is_some() {
                if let Some(gone) = msg.get("delete") {
                    let rids: Vec<String> = server
                        .tasks
                        .running
                        .iter()
                        .filter(|(_, h)| h.sid == sid && *gone == h.task.as_str())
                        .map(|(rid, _)| rid.clone())
                        .collect();
                    for rid in rids {
                        stop(server, &rid, &copy("task_notes.stopped"));
                    }
                    let st = server.tasks.stores.get_mut(&sid).unwrap();
                    st.tasks.retain(|t| t["id"] != *gone);
                    st.forget(gone);
                } else {
                    let given = msg["set"].as_object().map(|_| &msg["set"]);
                    let st = server.tasks.stores.get_mut(&sid).unwrap();
                    let old = given
                        .and_then(|g| st.find(&g["id"]))
                        .map(|i| st.tasks[i].clone());
                    let Some(given) = given.filter(|_| old.is_some() || st.tasks.len() < TASKS_MAX)
                    else {
                        return Err(copy("host_errors.task_limit"));
                    };
                    let (task, script) = clean(given, old.as_ref())?;
                    if let Some(script) = &script {
                        st.put_script(&task, script)
                            .map_err(|e| os_text(&e, None))?;
                    }
                    saved = Some(py_str(&task["id"]));
                    if old.is_some() {
                        for t in &mut st.tasks {
                            if t["id"] == task["id"] {
                                *t = task.clone();
                            }
                        }
                    } else {
                        st.tasks.push(task);
                    }
                }
                server.tasks.stores[&sid].save();
                changed(server);
            }
            let st = &server.tasks.stores[&sid];
            Ok(("tasks", listing(&server.tasks, st, &sid, saved)))
        }
        "task" => {
            let st = &server.tasks.stores[&sid];
            let Some(i) = st.find(&msg["id"]) else {
                return Err(copy("host_errors.no_task"));
            };
            let task = &st.tasks[i];
            Ok((
                "task",
                json!({"session": sid, "task": shown(&server.tasks, st, task, truthy(&msg["script"])),
                "runs": st.latest(task["id"].as_str(), RUNS_SHOWN), "clock": clock()}),
            ))
        }
        "run_task" => {
            let (task, script, stop_on) = if !msg["script"].is_null() {
                if s.meta["archived"] == true {
                    return Err(copy("host_errors.no_task"));
                }
                let (task, script) = inline(msg, truthy(&msg["waited"]))?;
                (task, script, Vec::new())
            } else {
                let stop_on = clean_stop_on(&msg["stop_on"])?;
                let st = &server.tasks.stores[&sid];
                let Some(i) = st.find(&msg["id"]).filter(|_| s.meta["archived"] != true) else {
                    return Err(copy("host_errors.no_task"));
                };
                (st.tasks[i].clone(), None, stop_on)
            };
            let inputs = if msg["inputs"].is_object() {
                msg["inputs"].clone()
            } else {
                json!({})
            };
            let run = begin(
                server,
                s,
                &task,
                None,
                "manual",
                Value::Null,
                &inputs,
                by,
                truthy(&msg["waited"]),
                script,
                stop_on,
            )?;
            Ok(("task_started", json!({"session": sid, "run": run})))
        }
        _ => {
            let rid = msg["run"].as_str().unwrap_or_default().to_owned();
            if !server.tasks.stores[&sid].runs.contains_key(&rid) || !msg["run"].is_string() {
                return Err(copy("host_errors.no_run"));
            }
            if op == "task_stop" {
                stop(server, &rid, &copy("task_notes.stopped"));
            }
            let st = &server.tasks.stores[&sid];
            let mut out = json!({"session": sid, "run": st.runs[&rid], "log": st.read_log(&rid, LOG_SHOWN),
                "bot": s.meta["bot"]["name"]});
            if truthy(&msg["pictures"]) {
                out["pictures"] = json!(st.pictures(&rid));
            }
            Ok(("task_run", out))
        }
    }
}

/// task_bind for the Bot s: one of a task's variables bound (or not), and looked at at once for its warning.
fn bind(
    server: &mut Server,
    s: &mut Session,
    msg: &Value,
) -> Result<(&'static str, Value), String> {
    if !truthy(&s.meta["bot"]) {
        return Err(copy("host_errors.tasks_bot_only"));
    }
    let sid = s.session_id().to_owned();
    let dir = server.dir.clone();
    let st = store(&mut server.tasks, &dir, s);
    let Some(i) = st.find(&msg["id"]) else {
        return Err(copy("host_errors.no_task"));
    };
    let task = &mut st.tasks[i];
    if !task["variables"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|v| v["name"] == msg["name"])
    {
        return Err(copy("tasks.no_variable"));
    }
    let name = msg["name"].as_str().unwrap_or_default().to_owned();
    let mut bindings = task["bindings"].as_object().cloned().unwrap_or_default();
    match taskvars::clean_binding(&msg["binding"]) {
        None => {
            bindings.shift_remove(&name);
        }
        Some(b) => {
            bindings.insert(name, b);
        }
    }
    task["bindings"] = Value::Object(bindings);
    let task = task.clone();
    st.save();
    server.dirty = true;
    let folder = st.folder.clone();
    look_at(server, &folder, &task);
    let st = &server.tasks.stores[&sid];
    let task = st.find(&task["id"]).map_or(task, |i| st.tasks[i].clone());
    Ok((
        "task",
        json!({"session": sid, "task": shown(&server.tasks, st, &task, false),
        "runs": st.latest(task["id"].as_str(), RUNS_SHOWN), "clock": clock()}),
    ))
}

/// task_choices for the Bot s: what a variable of its type could be bound to here.
fn choices(
    server: &mut Server,
    conn: u64,
    s: &Session,
    msg: &Value,
) -> Result<(&'static str, Value), String> {
    let kind = msg["type"].as_str().filter(|k| taskvars::TYPES.contains(k));
    let Some(kind) = kind else {
        return Err(copy("tasks.no_variable"));
    };
    if !truthy(&s.meta["bot"]) {
        return Err(copy("host_errors.tasks_bot_only"));
    }
    let allowed = taskvars::needs(kind).is_none_or(|need| server.allowed(conn, need, None));
    let got = if allowed {
        let mut lists = std::mem::take(&mut server.tasks.lists);
        let got = taskvars::choices(&mut lists, server, kind);
        server.tasks.lists = lists;
        got
    } else {
        Vec::new()
    };
    Ok((
        "task_choices",
        json!({"session": s.session_id(), "type": kind, "choices": got}),
    ))
}

/// task's bound variables looked at now: their warnings, kept and given back; heads told if they changed.
fn look_at(server: &mut Server, folder: &Path, task: &Value) -> BTreeMap<String, String> {
    let mut lists = std::mem::take(&mut server.tasks.lists);
    let said = taskvars::warnings(server, &mut lists, task);
    server.tasks.lists = lists;
    let key = (folder.to_owned(), py_str(&task["id"]));
    let was = server
        .tasks
        .warned
        .insert(key, said.clone())
        .unwrap_or_default();
    if was != said {
        server.dirty = true;
    }
    said
}

/// Every Bot's tasks' bound variables looked at, for their warnings (due's, every CHECK_S).
fn check_all(server: &mut Server) {
    let sids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| {
            truthy(&s.meta["bot"]) && s.meta["archived"] != true && s.deleting.is_none()
        })
        .map(|(sid, _)| sid.clone())
        .collect();
    let mut todo = Vec::new();
    for sid in sids {
        if let Some(st) = store_of(server, &sid) {
            for t in st.tasks.iter().filter(|t| truthy(&t["bindings"])) {
                todo.push((st.folder.clone(), t.clone()));
            }
        }
    }
    for (folder, task) in todo {
        look_at(server, &folder, &task);
    }
}

// ------------------------------------------------------------------------------------------------------------ runs

/// A run of task begun (or, one of it running already, kept as skipped): its record.
#[allow(clippy::too_many_arguments)]
fn begin(
    server: &mut Server,
    s: &mut Session,
    task: &Value,
    trigger: Option<&Value>,
    kind: &str,
    payload: Value,
    given: &Value,
    by: Value,
    waited: bool,
    script: Option<String>,
    stop_on: Vec<String>,
) -> Result<Value, String> {
    let sid = s.session_id().to_owned();
    let started_by = s.meta["started_by"].clone();
    let dir = server.dir.clone();
    store(&mut server.tasks, &dir, s);
    let empty = json!({});
    let fills = trigger.map_or(&Value::Null, |t| &t["fills"]);
    let (inputs, missing) = if task["id"] == INLINE {
        (loose(given), Vec::new())
    } else {
        fill(
            task,
            if payload.is_null() { &empty } else { &payload },
            fills,
            given,
        )?
    };
    if !missing.is_empty() {
        return Err(say(
            "tasks.missing",
            &[("fields", json!(missing.join(", ")))],
        ));
    }
    let at = now();
    let runner = runner(server, task);
    let st = server.tasks.stores.get_mut(&sid).unwrap();
    let path = st.script_path(task);
    let command = if runner.is_empty() {
        Value::Null
    } else {
        json!(
            runner
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(path.to_string_lossy().as_ref()))
                .map(quote)
                .collect::<Vec<_>>()
                .join(" ")
        )
    };
    let mut run = json!({"id": uuid::Uuid::new_v4().simple().to_string()[..16], "task": task["id"], "name": task["name"],
        "version": task["version"], "trigger": trigger.map_or(Value::Null, |t| t["id"].clone()), "kind": kind,
        "payload": if truthy(&payload) { payload.clone() } else { Value::Null }, "inputs": inputs, "status": "running",
        "started": at, "offset": local(at as i64).1, "asks": 0, "command": command});
    let kept: Vec<Value> = match &task["stop_on"] {
        Value::String(s) => vec![json!(s)],
        Value::Array(a) => a.clone(),
        _ => Vec::new(),
    };
    let mut texts: Vec<String> = Vec::new();
    for p in kept
        .iter()
        .filter_map(|p| text(p).map(str::to_owned))
        .chain(stop_on)
    {
        if !texts.contains(&p) {
            texts.push(p);
        }
    }
    if !texts.is_empty() {
        run["stop_on"] = json!(texts);
    }
    let tid = py_str(&task["id"]);
    if task["id"] != INLINE
        && server
            .tasks
            .running
            .values()
            .any(|h| h.sid == sid && h.task == tid)
    {
        let st = server.tasks.stores.get_mut(&sid).unwrap();
        let last = st.latest(Some(&tid), 1).into_iter().next();
        if let Some(last) = last.filter(|l| {
            l["status"] == "skipped" && l["kind"] == kind && l["trigger"] == run["trigger"]
        }) {
            let n = last["skips"].as_i64().unwrap_or(1) + 1;
            return Ok(st.update(
                last["id"].as_str().unwrap_or_default(),
                &[
                    ("skips", json!(n)),
                    ("ended", json!(at)),
                    (
                        "error",
                        json!(say("tasks.still_running_n", &[("n", json!(n))])),
                    ),
                ],
            ));
        }
        run["status"] = json!("skipped");
        run["ended"] = json!(at);
        run["seconds"] = json!(0);
        run["error"] = json!(copy("tasks.still_running"));
        st.put_run(run.clone());
        return Ok(run);
    }
    let st = server.tasks.stores.get_mut(&sid).unwrap();
    if let Some(script) = &script {
        st.put_script(task, script).map_err(|e| os_text(&e, None))?;
    }
    st.put_run(run.clone());
    let token = hex::encode(uuid::Uuid::new_v4().as_bytes());
    let rid = py_str(&run["id"]);
    server.tasks.running.insert(
        rid,
        Held {
            sid: sid.clone(),
            task: tid,
            name: py_str(&task["name"]),
            pid: None,
            started: at,
            token: token.clone(),
            stop: None,
            by: if kind == "manual" { by } else { started_by },
            waited,
            stop_on: texts,
            stopped_on: None,
            asking: 0,
            asked_at: None,
            input_s: 0.0,
        },
    );
    if let Some(host) = host_of(server) {
        tokio::spawn(go(host, sid, task.clone(), run.clone(), token));
    }
    changed(server);
    Ok(run)
}

/// A run, from its start to its end: its script run (or, a bot task's, its Bot asked), its record kept.
async fn go(host: Host, sid: String, task: Value, run: Value, token: String) {
    let rid = py_str(&run["id"]);
    let said = {
        let mut server = host.lock().unwrap();
        warn(&mut server, &sid, &task, &rid)
    };
    let (code, error) = if task["runtime"] == "bot" {
        let script = {
            let mut server = host.lock().unwrap();
            store_of(&mut server, &sid)
                .map(|st| st.script(&task))
                .unwrap_or_default()
        };
        let name = py_str(&task["name"]);
        let (_text, failed, _values) =
            ask(&host, &rid, script, &name, Vec::new(), false, None, false).await;
        (None, failed.then(|| copy("tasks.bot_failed")))
    } else {
        match run_script(&host, &sid, &task, &run, &token, &said).await {
            Ok(got) => got,
            Err(e) => (None, Some(e)),
        }
    };
    let hand_text;
    {
        let mut server = host.lock().unwrap();
        let (stopped, on, waited) = server
            .tasks
            .running
            .get(&rid)
            .map(|h| (h.stop.clone(), h.stopped_on.clone(), h.waited))
            .unwrap_or_default();
        let Some(st) = store_of(&mut server, &sid).or(None) else {
            server.tasks.running.remove(&rid);
            changed(&mut server);
            return;
        };
        let error = error.map(|e| st.mask_str(&rid, &e));
        let runtime_bot = task["runtime"] == "bot";
        let hand = (error.is_some() && stopped.is_none() || on.is_some())
            && truthy(&task["notify_failure"])
            && !runtime_bot
            && !truthy(
                &st.runs
                    .get(&rid)
                    .map_or(Value::Null, |r| r["handed"].clone()),
            );
        let told = (error.is_none() && stopped.is_none() || task["id"] == INLINE)
            && truthy(&task["notify_exit"])
            && !runtime_bot
            && !waited;
        let ended = now();
        let status = if stopped.is_some() {
            "stopped"
        } else if error.is_some() {
            "failed"
        } else {
            "done"
        };
        st.update(
            &rid,
            &[
                ("status", json!(status)),
                ("ended", json!(ended)),
                (
                    "seconds",
                    json!(round3(ended - run["started"].as_f64().unwrap_or(ended))),
                ),
                ("exit", json!(code)),
                ("error", json!(stopped.clone().or(error.clone()))),
                ("handed", if hand { json!(true) } else { Value::Null }),
                ("stopped_on", on.clone().unwrap_or(Value::Null)),
            ],
        );
        hand_text = hand.then(|| {
            let tail = st
                .read_log(&rid, 40)
                .iter()
                .map(|x| format!("{}: {}", py_str(&x["kind"]), py_str(&x["text"])))
                .collect::<Vec<_>>()
                .join("\n");
            say(
                "tasks.handed",
                &[
                    (
                        "error",
                        json!(stopped.clone().or(error.clone()).unwrap_or_default()),
                    ),
                    ("log", json!(tail)),
                ],
            )
        });
        server.tasks.running.remove(&rid);
        server.tasks.polled.retain(|k, _| k.0 != sid);
        eprintln!(
            "baude-server: task {} of {sid}: {status}{}",
            py_repr(&task["name"]),
            error
                .as_ref()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default()
        );
        changed(&mut server);
        if hand_text.is_none() && told {
            notify(&mut server, &sid, &task, &rid);
        }
    }
    if let Some(text) = hand_text {
        let name = py_str(&task["name"]);
        let handed = Some((sid.clone(), py_str(&task["id"])));
        let _ = ask(&host, &rid, text, &name, Vec::new(), true, handed, false).await;
    }
}

/// A run's task's bound variables looked at as it starts: each that isn't there now a warning in its log.
fn warn(server: &mut Server, sid: &str, task: &Value, rid: &str) -> BTreeMap<String, String> {
    if !truthy(&task["bindings"]) {
        return BTreeMap::new();
    }
    let Some(folder) = store_of(server, sid).map(|st| st.folder.clone()) else {
        return BTreeMap::new();
    };
    let said = look_at(server, &folder, task);
    if let Some(st) = server.tasks.stores.get(sid) {
        for (name, w) in &said {
            st.log(
                rid,
                "warning",
                &say(
                    "tasks.variable_warning",
                    &[("name", json!(name)), ("warning", json!(w))],
                ),
                &[("variable", json!(name))],
            );
        }
    }
    said
}

/// What a run that finished says to its Bot: the head and table, that nothing's asked, then its last say(), else
/// the end of its output.
fn finished_text(st: &Store, task: &Value, rid: &str) -> String {
    let log: Vec<Value> = st
        .read_log(rid, 200)
        .into_iter()
        .filter(|x| matches!(x["kind"].as_str(), Some("say" | "out" | "err")))
        .collect();
    let said: Vec<&Value> = log.iter().filter(|x| x["kind"] == "say").collect();
    let end = if let Some(last) = said.last() {
        say(
            "tasks.finished_said",
            &[("text", json!(tail(&py_str(&last["text"]), ENDING_MAX)))],
        )
    } else if !log.is_empty() {
        let lines: Vec<String> = log[log.len().saturating_sub(LOG_ENDING)..]
            .iter()
            .map(|x| py_str(&x["text"]))
            .collect();
        say(
            "tasks.finished_output",
            &[("text", json!(tail(&lines.join("\n"), ENDING_MAX)))],
        )
    } else {
        String::new()
    };
    let run = &st.runs[rid];
    let error = text(&run["error"]).unwrap_or("done");
    [
        asked_head(&py_str(&task["name"]), &py_str(&task["id"]), run, error),
        copy("tasks.finished"),
        end,
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

/// A finished run's Bot told (not an ask): kept as the Bot's one notice of the task till it's idle.
fn notify(server: &mut Server, sid: &str, task: &Value, rid: &str) {
    let Some(st) = server.tasks.stores.get(sid) else {
        return;
    };
    if !st.runs.contains_key(rid) {
        return;
    }
    let text = finished_text(st, task, rid);
    let sender = json!({"kind": "host", "name": sender_name(&py_str(&task["name"])), "host": server.id(),
        "host_name": server.name(), "session": sid, "task": task["id"], "run": rid});
    let key = format!(
        "task:{}",
        if task["id"] == INLINE {
            rid.to_owned()
        } else {
            py_str(&task["id"])
        }
    );
    crate::reports::add(server, sid, &text, sender, Some(key));
}

/// A python or shell task's script run: (its exit code, why it failed or None).
async fn run_script(
    host: &Host,
    sid: &str,
    task: &Value,
    run: &Value,
    token: &str,
    said: &BTreeMap<String, String>,
) -> Result<(Option<i32>, Option<String>), String> {
    let rid = py_str(&run["id"]);
    let timeout_s = task["timeout_s"].as_f64().unwrap_or(TIMEOUT_S as f64);
    let mut child = {
        let mut server = host.lock().unwrap();
        let runner = runner(&mut server, task);
        let Some(st) = store_of(&mut server, sid) else {
            return Ok((None, None));
        };
        let path = st.script_path(task);
        let st_folder = st.folder.clone();
        let cwd = server
            .sessions
            .get(sid)
            .and_then(|s| text(&s.meta["cwd"]).map(PathBuf::from))
            .filter(|c| c.is_dir())
            .unwrap_or(st_folder);
        let bot = bot_of(&server, &json!({"run": rid, "token": token}));
        let bot_json = dumps(&bot);
        let script_dir = server.checkout.join("baudelib").join("script");
        let python_path = match std::env::var("PYTHONPATH").ok().filter(|p| !p.is_empty()) {
            Some(p) => format!("{}:{p}", script_dir.display()),
            None => script_dir.display().to_string(),
        };
        let held = server.tasks.running.get(&rid);
        if held.is_none_or(|h| h.stop.is_some()) {
            return Ok((None, None));
        }
        let mut command = Command::new(&runner[0]);
        command
            .args(&runner[1..])
            .arg(&path)
            .current_dir(&cwd)
            .env("BAUDE_SOCKET", &server.tasks.socket)
            .env("BAUDE_TASK_RUN", &rid)
            .env("BAUDE_SPAWNED_BY", sid)
            .env("BAUDE_TASK_BOT", &bot_json)
            .env("BAUDE_BOT_OF", &bot_json)
            .env("BAUDE_TASK_TOKEN", token)
            .env("BAUDE_TASK_INPUTS", dumps(&run["inputs"]))
            .env(
                "BAUDE_TASK_PAYLOAD",
                if truthy(&run["payload"]) {
                    dumps(&run["payload"])
                } else {
                    "{}".to_owned()
                },
            )
            .env("BAUDE_TASK_NAME", py_str(&task["name"]))
            .env(
                "BAUDE_WIRE_VERSION",
                baude_wire::constants::VERSION.to_string(),
            )
            .env("BAUDE_TASK_VARS", dumps(&taskvars::for_script(task, said)))
            .env("PYTHONPATH", python_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in run["inputs"].as_object().into_iter().flatten() {
            command.env(
                format!("BAUDE_IN_{}", k.to_uppercase()),
                v.as_str().map_or_else(|| dumps(v), str::to_owned),
            );
        }
        // (start_new_session: its own session and process group, killed as one)
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let child = command.spawn().map_err(|e| {
            let missing = if cwd.is_dir() {
                Path::new(&runner[0])
            } else {
                cwd.as_path()
            };
            format!("{}: {}", os_error_name(&e), os_text(&e, Some(missing)))
        })?;
        let pid = child.id().unwrap_or(0);
        if let Some(h) = server.tasks.running.get_mut(&rid) {
            h.pid = Some(pid);
        }
        if let Some(st) = server.tasks.stores.get_mut(sid) {
            st.update(&rid, &[("pid", json!(pid)), ("pgid", json!(pid))]);
        }
        child
    };
    let pid = child.id().unwrap_or(0) as i32;
    let readers =
        [
            child.stdout.take().map(|out| {
                tokio::spawn(read(host.clone(), sid.to_owned(), rid.clone(), "out", out))
            }),
            child.stderr.take().map(|err| {
                tokio::spawn(read(host.clone(), sid.to_owned(), rid.clone(), "err", err))
            }),
        ];
    let begun = Instant::now();
    let (mut code, mut timed_out, mut stopped) = (None, false, false);
    loop {
        tokio::select! {
            status = child.wait() => {
                code = status.ok().map(exit_code);
                break;
            }
            _ = sleep(TICK) => {
                let server = host.lock().unwrap();
                let Some(h) = server.tasks.running.get(&rid) else { break };
                if h.stop.is_some() {
                    stopped = true;
                    break;
                }
                if begun.elapsed().as_secs_f64() - input_s(h) > timeout_s {
                    timed_out = true;
                    break;
                }
            }
        }
    }
    if !stopped && code.is_some() {
        stopped = host
            .lock()
            .unwrap()
            .tasks
            .running
            .get(&rid)
            .is_some_and(|h| h.stop.is_some());
    }
    let error = if timed_out || stopped {
        kill(&mut child, pid).await;
        code = child.wait().await.ok().map(exit_code);
        timed_out.then(|| say("tasks.timed_out", &[("seconds", task["timeout_s"].clone())]))
    } else if code == Some(0) {
        None
    } else {
        Some(say(
            "tasks.exited",
            &[("code", code.map_or(json!("None"), |c| json!(c)))],
        ))
    };
    let join = if timed_out || stopped {
        2 * GRACE
    } else {
        Duration::from_secs(5)
    };
    for reader in readers.into_iter().flatten() {
        let _ = tokio::time::timeout(join, reader).await;
    }
    Ok((code, error))
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| -status.signal().unwrap_or(0))
}

/// A script's process group told to stop, then, GRACE on, killed (its script gone by then or not).
async fn kill(child: &mut tokio::process::Child, pid: i32) {
    if pid <= 0 {
        return;
    }
    unsafe { libc::killpg(pid, libc::SIGTERM) };
    let _ = tokio::time::timeout(GRACE, child.wait()).await;
    let end = Instant::now() + GRACE;
    while Instant::now() < end {
        if unsafe { libc::killpg(pid, 0) } != 0 {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
    unsafe { libc::killpg(pid, libc::SIGKILL) };
}

async fn read(
    host: Host,
    sid: String,
    rid: String,
    kind: &'static str,
    pipe: impl tokio::io::AsyncRead + Unpin,
) {
    let mut reader = BufReader::new(pipe);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let mut text = String::from_utf8_lossy(&buf).into_owned();
        while text.ends_with('\n') {
            text.pop();
        }
        let mut server = host.lock().unwrap();
        line(&mut server, &sid, &rid, kind, &text, &[]);
    }
}

/// How long a run's waited for input, all told: what its timeout_s doesn't count.
fn input_s(h: &Held) -> f64 {
    h.input_s
        + if h.asking > 0 {
            h.asked_at.map_or(0.0, |at| at.elapsed().as_secs_f64())
        } else {
            0.0
        }
}

/// A line in the run rid's log; one of WATCHED with one of its stop_on texts in it, the run stopped.
fn line(server: &mut Server, sid: &str, rid: &str, kind: &str, text: &str, more: &[(&str, Value)]) {
    let Some(st) = server.tasks.stores.get(sid) else {
        return;
    };
    st.log(rid, kind, text, more);
    if !WATCHED.contains(&kind) {
        return;
    }
    let Some(h) = server.tasks.running.get(rid) else {
        return;
    };
    if h.stop_on.is_empty() || h.stop.is_some() {
        return;
    }
    let seen = cut(text, STOP_ON_SEEN);
    let Some(hit) = h
        .stop_on
        .iter()
        .find(|t| seen.contains(t.as_str()))
        .cloned()
    else {
        return;
    };
    let said = st.mask_str(rid, text);
    if let Some(h) = server.tasks.running.get_mut(rid) {
        h.stopped_on =
            Some(json!({"pattern": hit, "kind": kind, "line": cut(&said, STOP_ON_SEEN)}));
    }
    stop(
        server,
        rid,
        &say(
            "tasks.stopped_on",
            &[("line", json!(cut(&said, ENDING_MAX)))],
        ),
    );
}

/// A run stopped (why: said in it): its script told to stop at once, an ask it waits on let go of.
fn stop(server: &mut Server, rid: &str, why: &str) {
    let Some(h) = server.tasks.running.get_mut(rid) else {
        return;
    };
    h.stop = Some(why.to_owned());
    let (sid, pid) = (h.sid.clone(), h.pid);
    let keys = server.tasks.waiting.get(&sid).cloned().unwrap_or_default();
    for k in keys {
        if let Some(w) = server.tasks.waits.get_mut(&k).filter(|w| w.run == rid) {
            w.text = Some(why.to_owned());
            w.failed = true;
            w.done = true;
        }
    }
    if let Some(pid) = pid.filter(|p| *p > 0) {
        unsafe { libc::killpg(pid as i32, libc::SIGTERM) };
    }
}

/// Every run stopped: the host's going.
pub(crate) fn stop_all(server: &mut Server) {
    let rids: Vec<String> = server.tasks.running.keys().cloned().collect();
    for rid in rids {
        stop(server, &rid, &copy("tasks.host_stopped"));
    }
}

/// Each run going, as a pending restart lists it (RestartBlocker).
pub(crate) fn blocking(server: &Server) -> Vec<Value> {
    server
        .tasks
        .running
        .iter()
        .map(|(rid, r)| {
            let mut b = json!({"kind": "task", "session": r.sid, "task": r.task, "run": rid, "name": r.name,
                "what": if r.asking > 0 { copy("tasks.waiting_input") } else { copy("tasks.task_running") }});
            if r.asking > 0 {
                b["waiting"] = json!(true);
            }
            b
        })
        .collect()
}

/// Does the host have tasks to keep it running (a run going, a trigger to fire)?
pub(crate) fn keeps_host(server: &Server) -> bool {
    !server.tasks.running.is_empty()
        || server.sessions.values().any(|s| {
            truthy(&s.meta["bot"])
                && s.meta["archived"] != true
                && server.tasks.stores.get(s.session_id()).is_some_and(|st| {
                    st.tasks.iter().any(|t| {
                        !truthy(&t["paused"])
                            && t["triggers"].as_array().is_some_and(|ts| {
                                ts.iter()
                                    .any(|t| t["kind"] == "git_push" || truthy(&t["next"]))
                            })
                    })
                })
        })
}

// ---------------------------------------------------------------------------------------------------- a script's

/// The run a script names, if its token is right: its Bot's id.
fn held_sid(server: &Server, msg: &Value) -> Option<String> {
    let h = server.tasks.running.get(msg["run"].as_str()?)?;
    let given = match &msg["token"] {
        Value::Null => String::new(),
        v => py_str(v),
    };
    // (compared in constant time, as secrets.compare_digest)
    let (a, b) = (given.as_bytes(), h.token.as_bytes());
    let differ = a.len() != b.len() || a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) != 0;
    (!differ).then(|| h.sid.clone())
}

/// Is msg's run going here, its token right (decide's check)?
#[allow(dead_code)] // (decide's, when its module is ported: BaudeInternal#603)
pub(crate) fn held(server: &Server, msg: &Value) -> bool {
    held_sid(server, msg).is_some()
}

/// The Bot ({id, name, host}) whose run given ({run, token}) names, if it's going here and its token's right.
pub(crate) fn bot_of(server: &Server, given: &Value) -> Value {
    if !given.is_object() {
        return Value::Null;
    }
    let Some(sid) = held_sid(server, given) else {
        return Value::Null;
    };
    let name = server
        .sessions
        .get(&sid)
        .and_then(|s| text(&s.meta["bot"]["name"]).map(str::to_owned))
        .unwrap_or_else(|| "Bot".to_owned());
    json!({"id": sid, "name": name, "host": server.id()})
}

/// A hello with a task's {run, token}: the connection its run's Bot's from now on (Some(started_by) to judge it
/// as), or refused.
pub(crate) fn hello(server: &mut Server, conn: u64, msg: &Value) -> Result<Value, Value> {
    let bot = bot_of(server, &msg["task"]);
    if bot.is_null() {
        return Err(refused(
            msg,
            "access_denied",
            "access denied",
            say("host_errors.no_task_token", &[]),
        ));
    }
    let sid = bot["id"].as_str().unwrap_or_default().to_owned();
    if let Some(c) = server.connections.get_mut(&conn) {
        c.task = Some(json!({"run": msg["task"]["run"], "bot": bot}));
        c.acting = Some(sid.clone());
    }
    Ok(server
        .sessions
        .get(&sid)
        .map_or(Value::Null, |s| s.meta["started_by"].clone()))
}

/// task_report and task_ask, a task's script's on this machine's socket.
pub(crate) fn script_op(server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    if server
        .connections
        .get(&conn)
        .is_some_and(|c| c.origin.is_some())
    {
        return Some(crate::server::deny(msg, "shell"));
    }
    if msg["op"] == "task_report" {
        return Some(match report(server, msg) {
            Ok(()) => reply(msg, "task_reported", json!({})),
            Err(e) => error(msg, e),
        });
    }
    let host = host_of(server)?;
    let msg = msg.clone();
    tokio::spawn(async move {
        let answer = match script_ask(&host, &msg).await {
            Ok((said, values)) => {
                reply(&msg, "task_answer", json!({"text": said, "values": values}))
            }
            Err(e) => error(&msg, e),
        };
        host.lock().unwrap().send(conn, answer);
    });
    None
}

fn report(server: &mut Server, msg: &Value) -> Result<(), String> {
    let sid = held_sid(server, msg).ok_or_else(|| copy("host_errors.no_run"))?;
    let rid = msg["run"].as_str().unwrap_or_default().to_owned();
    let Some(st) = server.tasks.stores.get_mut(&sid) else {
        return Err(copy("host_errors.no_run"));
    };
    if let Some(secret) = msg.get("secret") {
        if !st.keep_secret(&rid, secret)? {
            st.log(
                &rid,
                "warning",
                &say("tasks.secret_short", &[("n", json!(SECRET_MIN))]),
                &[],
            );
        }
    }
    if msg.get("say").is_none() && !truthy(&msg["pictures"]) {
        return Ok(());
    }
    let (mut shown, mut why) = (Value::Null, None);
    if truthy(&msg["pictures"]) {
        match st.keep_pictures(&rid, &msg["pictures"]) {
            Ok(got) => shown = json!(got),
            Err(e) => why = Some(e),
        }
    }
    let said = if truthy(&msg["say"]) {
        py_str(&msg["say"])
    } else {
        String::new()
    };
    line(server, &sid, &rid, "say", &said, &[("pictures", shown)]);
    if let (Some(why), Some(st)) = (why, server.tasks.stores.get(&sid)) {
        st.log(
            &rid,
            "warning",
            &say("tasks.pictures_not_kept", &[("why", json!(why))]),
            &[],
        );
    }
    Ok(())
}

/// task_ask's answer (text, values), once its Bot's answered it.
async fn script_ask(host: &Host, msg: &Value) -> Result<(String, Value), String> {
    let rid = msg["run"].as_str().unwrap_or_default().to_owned();
    let (sid, form, text, name, tool) = {
        let mut server = host.lock().unwrap();
        let sid = held_sid(&server, msg).ok_or_else(|| copy("host_errors.no_run"))?;
        let form = match msg["form"].as_array() {
            Some(form) => form
                .iter()
                .map(clean_field)
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };
        let text = if truthy(&msg["text"]) {
            py_str(&msg["text"])
        } else {
            String::new()
        };
        let held_task = server.tasks.running[&rid].task.clone();
        let held_name = server.tasks.running[&rid].name.clone();
        let st = server
            .tasks
            .stores
            .get_mut(&sid)
            .ok_or_else(|| copy("host_errors.no_run"))?;
        let task = st
            .find(&json!(held_task))
            .map(|i| st.tasks[i].clone())
            .unwrap_or_else(|| json!({"name": if held_name.is_empty() { "Task".to_owned() } else { held_name }, "notify_failure": false}));
        if truthy(&msg["error"]) {
            if !truthy(&task["notify_failure"]) {
                return Err(copy("host_errors.task_no_fallback"));
            }
            st.update(&rid, &[("handed", json!(true))]);
        }
        let tool = server.sessions.get(&sid).is_some_and(|s| {
            matches!(
                sessions::program(&s.meta["model"]),
                "claude" | "pi" | "codex"
            )
        });
        (sid, form, text, py_str(&task["name"]), tool)
    };
    let (said, failed, values) = ask(
        host,
        &rid,
        text,
        &name,
        form.clone(),
        truthy(&msg["error"]),
        None,
        tool,
    )
    .await;
    if failed {
        return Err(if said.is_empty() {
            copy("tasks.bot_failed")
        } else {
            said
        });
    }
    if tool || form.is_empty() {
        return Ok((said, if form.is_empty() { Value::Null } else { values }));
    }
    let (mut values, mut wrong) = in_reply(&said, &form);
    let mut said = said;
    if let Some(w) = wrong.clone() {
        let again = format!("{}\n\n{}", not_as_asked(&w), form_said(&form, false));
        let (got, failed, _) = ask(host, &rid, again, &name, Vec::new(), false, None, false).await;
        (values, wrong) = if failed {
            (None, Some(got.clone()))
        } else {
            in_reply(&got, &form)
        };
        said = got;
        if let Some(w) = wrong {
            return Err(not_as_asked(&w));
        }
    }
    let values = values.unwrap_or(Value::Null);
    let server = host.lock().unwrap();
    if let Some(st) = server.tasks.stores.get(&sid) {
        st.log(
            &rid,
            "answer",
            &dumps(&values),
            &[("values", values.clone())],
        );
    }
    Ok((said, values))
}

// ------------------------------------------------------------------------------------------------- asking a Bot

fn stop_of(server: &Server, rid: &str, live: bool) -> Option<String> {
    if !live {
        return None;
    }
    server.tasks.running.get(rid).and_then(|h| h.stop.clone())
}

/// (what the Bot said, failed, values) for text given a run's Bot as a turn of its own. handed: an ended run's
/// (sid, task), its failure handed on; else the run's as it's going. One ask of a Bot at a time.
#[allow(clippy::too_many_arguments)]
async fn ask(
    host: &Host,
    rid: &str,
    text: String,
    name: &str,
    form: Vec<Value>,
    error: bool,
    handed: Option<(String, String)>,
    tool: bool,
) -> (String, bool, Value) {
    let live = handed.is_none();
    let (sid, tid) = {
        let mut server = host.lock().unwrap();
        let ctx = match handed {
            Some(ctx) => Some(ctx),
            None => server
                .tasks
                .running
                .get(rid)
                .map(|h| (h.sid.clone(), h.task.clone())),
        };
        let Some(ctx) = ctx else {
            return (copy("host_errors.no_run"), true, Value::Null);
        };
        if live {
            waiting(&mut server, rid, true);
        }
        ctx
    };
    let end = Instant::now() + Duration::from_secs_f64(ASK_S);
    let got = loop {
        {
            let mut server = host.lock().unwrap();
            if server.tasks.turns.insert(sid.clone()) {
                break None;
            }
            let stop = stop_of(&server, rid, live);
            if stop.is_some() || Instant::now() > end {
                break Some((
                    stop.unwrap_or_else(|| copy("tasks.no_answer")),
                    true,
                    Value::Null,
                ));
            }
        }
        sleep(TICK).await;
    };
    let got = match got {
        Some(got) => got,
        None => {
            let got = ask_turn(
                host, rid, &sid, &tid, text, name, form, error, live, end, tool,
            )
            .await;
            host.lock().unwrap().tasks.turns.remove(&sid);
            got
        }
    };
    if live {
        waiting(&mut host.lock().unwrap(), rid, false);
    }
    got
}

/// A run going waiting for input (on), or not any more: asking, its clock stopped meanwhile, or running again.
fn waiting(server: &mut Server, rid: &str, on: bool) {
    let Some(h) = server.tasks.running.get_mut(rid) else {
        changed(server);
        return;
    };
    h.asking += if on { 1 } else { -1 };
    let n = h.asking;
    if on && n == 1 {
        h.asked_at = Some(Instant::now());
    } else if !on && n == 0 {
        h.input_s += h
            .asked_at
            .take()
            .map_or(0.0, |at| at.elapsed().as_secs_f64());
    }
    let sid = h.sid.clone();
    if (if on { n == 1 } else { n == 0 })
        && let Some(st) = server.tasks.stores.get_mut(&sid)
        && matches!(
            st.runs.get(rid).and_then(|r| r["status"].as_str()),
            Some("running" | "asking")
        )
    {
        st.update(
            rid,
            &[("status", json!(if on { "asking" } else { "running" }))],
        );
    }
    changed(server);
}

#[allow(clippy::too_many_arguments)]
async fn ask_turn(
    host: &Host,
    rid: &str,
    sid: &str,
    tid: &str,
    text: String,
    name: &str,
    form: Vec<Value>,
    error: bool,
    live: bool,
    end: Instant,
    tool: bool,
) -> (String, bool, Value) {
    let (key, mut said) = {
        let mut server = host.lock().unwrap();
        let stop = stop_of(&server, rid, live);
        if live && !server.tasks.running.contains_key(rid)
            || !server.tasks.stores.contains_key(sid)
            || stop.is_some()
        {
            return (
                stop.unwrap_or_else(|| copy("host_errors.no_run")),
                true,
                Value::Null,
            );
        }
        let st = server.tasks.stores.get_mut(sid).unwrap();
        let text = st.mask_str(rid, &text);
        let form = st.mask_form(rid, &form);
        st.log(
            rid,
            "ask",
            &text,
            &[("error", if error { json!(true) } else { Value::Null })],
        );
        if live {
            let asks = st
                .runs
                .get(rid)
                .and_then(|r| r["asks"].as_i64())
                .unwrap_or(0)
                + 1;
            st.update(rid, &[("asks", json!(asks))]);
        }
        let run = st
            .runs
            .get(rid)
            .cloned()
            .unwrap_or_else(|| json!({"id": rid}));
        let mut said = format!(
            "{}\n\n{text}",
            asked_head(name, tid, &run, if error { "error" } else { "" })
        );
        if tool {
            said.push_str(&format!("\n\n{}", form_said(&form, true)));
        } else if !form.is_empty() {
            said.push_str(&format!("\n\n{}", form_said(&form, false)));
        }
        server.tasks.next_wait += 1;
        let key = server.tasks.next_wait;
        server.tasks.waits.insert(
            key,
            Wait {
                run: rid.to_owned(),
                name: name.to_owned(),
                done: false,
                text: None,
                failed: false,
                said: new_id(),
                live,
                tool,
                form,
                answered: false,
                values: Value::Null,
                refused: None,
                queued: false,
            },
        );
        (key, said)
    };
    let mut reminded = false;
    loop {
        if let Some((why, failed)) = send(host, sid, rid, tid, key, &said, name, live, end).await {
            host.lock().unwrap().tasks.waits.remove(&key);
            return (why, failed, Value::Null);
        }
        let mut server = host.lock().unwrap();
        let w = server.tasks.waits.get_mut(&key).unwrap();
        if !tool || w.answered || w.failed || reminded {
            break;
        }
        reminded = true;
        w.done = false;
        said = say("tasks.answer_reminder", &[("run", json!(rid))]);
        w.said = new_id();
    }
    let mut server = host.lock().unwrap();
    let mut w = server.tasks.waits.remove(&key).unwrap();
    if tool && !w.answered && !w.failed {
        w.text = Some(match &w.refused {
            Some(wrong) => say("tasks.answer_refused", &[("wrong", json!(wrong))]),
            None => copy("tasks.not_answered"),
        });
        w.failed = true;
    }
    if let Some(st) = server.tasks.stores.get(sid) {
        if w.failed || w.form.is_empty() {
            st.log(
                rid,
                "answer",
                w.text.as_deref().unwrap_or_default(),
                &[("error", if w.failed { json!(true) } else { Value::Null })],
            );
        } else if tool {
            st.log(
                rid,
                "answer",
                &dumps(&w.values),
                &[("values", w.values.clone())],
            );
        }
    }
    publish(&server.tasks);
    (w.text.unwrap_or_default(), w.failed, w.values)
}

/// said sent the Bot sid and waited for: None, or (why, true) if it couldn't be sent. At a turn, it's put in the
/// Bot's queue at once and sent as the turn ends.
#[allow(clippy::too_many_arguments)]
async fn send(
    host: &Host,
    sid: &str,
    rid: &str,
    tid: &str,
    key: u64,
    said: &str,
    name: &str,
    live: bool,
    end: Instant,
) -> Option<(String, bool)> {
    {
        let mut server = host.lock().unwrap();
        let sender = json!({"kind": "host", "name": sender_name(name), "host": server.id(), "host_name": server.name(),
            "session": sid, "task": tid, "run": rid});
        let said_id = server.tasks.waits[&key].said.clone();
        let Some(mut s) = server.sessions.remove(sid) else {
            return Some((copy("host_errors.no_task"), true));
        };
        if s.deleting.is_some() || s.meta["archived"] == true {
            server.sessions.insert(sid.to_owned(), s);
            return Some((copy("host_errors.no_task"), true));
        }
        server
            .tasks
            .waiting
            .entry(sid.to_owned())
            .or_default()
            .push(key);
        if s.busy {
            server.tasks.waits.get_mut(&key).unwrap().queued = true;
            let q = sessions::queue(&s);
            let mut turns = q["turns"].as_array().cloned().unwrap_or_default();
            turns.push(json!({"id": said_id, "text": said, "content": said, "at": now(), "sender": sender}));
            let _ = sessions::put_queue(&server, &mut s, &turns, q["upto"].as_str(), None);
            server.sessions.insert(sid.to_owned(), s);
        } else {
            let value = json!({"type": "user", "uuid": said_id, "message": {"role": "user", "content": said}});
            let sent = sessions::take_input(&mut server, &mut s, value, sender);
            server.sessions.insert(sid.to_owned(), s);
            if let Err(e) = sent {
                if let Some(list) = server.tasks.waiting.get_mut(sid) {
                    list.retain(|k| *k != key);
                }
                if let Some(st) = server.tasks.stores.get(sid) {
                    st.log(rid, "answer", &e, &[]);
                }
                publish(&server.tasks);
                return Some((e, true));
            }
        }
        publish(&server.tasks);
    }
    loop {
        sleep(TICK).await;
        let mut server = host.lock().unwrap();
        let stop = stop_of(&server, rid, live);
        let w = &server.tasks.waits[&key];
        if w.done || stop.is_some() || Instant::now() > end {
            break;
        }
        if w.queued {
            let said_id = w.said.clone();
            let there = server.sessions.get(sid).is_some_and(|s| {
                sessions::queue(s)["turns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|t| t["id"] == said_id.as_str())
            });
            if !there {
                let w = server.tasks.waits.get_mut(&key).unwrap();
                w.text = Some(copy("tasks.not_answered"));
                w.failed = true;
                break;
            }
        }
    }
    let mut server = host.lock().unwrap();
    let (queued, said_id) = {
        let w = &server.tasks.waits[&key];
        (w.queued, w.said.clone())
    };
    if queued && let Some(mut s) = server.sessions.remove(sid) {
        let q = sessions::queue(&s);
        let turns: Vec<Value> = q["turns"].as_array().cloned().unwrap_or_default();
        if turns.iter().any(|t| t["id"] == said_id.as_str()) {
            let rest: Vec<Value> = turns
                .into_iter()
                .filter(|t| t["id"] != said_id.as_str())
                .collect();
            let _ = sessions::put_queue(&server, &mut s, &rest, q["upto"].as_str(), None);
        }
        server.sessions.insert(sid.to_owned(), s);
    }
    if let Some(list) = server.tasks.waiting.get_mut(sid) {
        list.retain(|k| *k != key);
    }
    let stop = stop_of(&server, rid, live);
    let w = server.tasks.waits.get_mut(&key).unwrap();
    if !w.done && !w.failed {
        w.text = Some(stop.unwrap_or_else(|| copy("tasks.no_answer")));
        w.failed = true;
    }
    publish(&server.tasks);
    None
}

/// answer_task: the ask of the run msg names that's waiting on the Bot s, answered, its run going on at once.
fn answer(server: &mut Server, s: &Session, msg: &Value) -> Result<(&'static str, Value), String> {
    let sid = s.session_id();
    let rid = &msg["run"];
    let key = server.tasks.waiting.get(sid).and_then(|keys| {
        keys.iter().copied().find(|k| {
            server
                .tasks
                .waits
                .get(k)
                .is_some_and(|w| *rid == w.run.as_str() && w.tool)
        })
    });
    let Some(key) = key else {
        return Err(say(
            "host_errors.task_not_asking",
            &[("run", json!(py_str(rid)))],
        ));
    };
    let w = server.tasks.waits.get_mut(&key).unwrap();
    let (mut values, mut said) = (Value::Null, String::new());
    if !w.form.is_empty() {
        let (got, wrong) = answered(&msg["answer"], &w.form);
        if let Some(wrong) = wrong {
            w.refused = Some(wrong.clone());
            return Err(format!(
                "{}\n\n{}",
                not_as_asked(&wrong),
                form_said(&w.form, true)
            ));
        }
        values = got.unwrap_or(Value::Null);
    } else {
        said = msg["text"].as_str().unwrap_or_default().to_owned();
        if said.trim().is_empty() {
            w.refused = Some(copy("tasks.answer_no_text"));
            return Err(not_as_asked(&copy("tasks.answer_no_text")));
        }
    }
    w.answered = true;
    w.values = values.clone();
    w.text = Some(said.clone());
    w.done = true;
    let name = w.name.clone();
    if let Some(list) = server.tasks.waiting.get_mut(sid) {
        list.retain(|k| *k != key);
    }
    publish(&server.tasks);
    let mut out = json!({"session": sid, "run": rid, "task": name});
    if values.is_null() {
        out["text"] = json!(said);
    } else {
        out["values"] = values;
    }
    Ok(("task_answered", out))
}

/// Is an ask of one of the Bot sid's tasks waiting on it (sent, or to be sent once it's idle)?
pub(crate) fn asking(server: &Server, sid: &str) -> bool {
    server.tasks.waiting.get(sid).is_some_and(|w| !w.is_empty()) || server.tasks.turns.contains(sid)
}

/// s's agent ended with its tasks' asks sent it unanswered: each failed at once.
pub(crate) fn agent_gone(server: &mut Server, sid: &str) {
    settle(server, sid, |w| {
        w.text = Some(copy("tasks.agent_gone"));
        w.failed = true;
    });
}

/// s's turn ended (its result, msg): the ask it was sent for, answered with what it said.
pub(crate) fn turn_over(server: &mut Server, sid: &str, msg: &Value) {
    let result = if truthy(&msg["result"]) {
        py_str(&msg["result"])
    } else {
        String::new()
    };
    let failed = truthy(&msg["is_error"]);
    settle(server, sid, |w| {
        w.text = Some(result.clone());
        w.failed = failed;
    });
}

fn settle(server: &mut Server, sid: &str, mut how: impl FnMut(&mut Wait)) {
    let keys = server.tasks.waiting.remove(sid).unwrap_or_default();
    let mut left = Vec::new();
    for k in keys {
        let Some(w) = server.tasks.waits.get_mut(&k) else {
            continue;
        };
        if w.queued {
            left.push(k);
            continue;
        }
        how(w);
        w.done = true;
    }
    if !left.is_empty() {
        server.tasks.waiting.insert(sid.to_owned(), left);
    }
    publish(&server.tasks);
}

/// Tasks' asks its Bot's queue held (their ids), sent it now: its turn's end is their answer from here.
pub(crate) fn unqueued(server: &mut Server, sid: &str, ids: &[Value]) {
    for k in server.tasks.waiting.get(sid).cloned().unwrap_or_default() {
        if let Some(w) = server.tasks.waits.get_mut(&k)
            && ids.iter().any(|i| *i == w.said.as_str())
        {
            w.queued = false;
        }
    }
}

// --------------------------------------------------------------------------------------- the chats a run starts

/// The run going that a start names (its task_run: {run, token}): {sid, task, run, name, by}, or its error.
pub(crate) fn from_run(server: &Server, given: &Value) -> Result<Value, String> {
    let sid = held_sid(server, given).ok_or_else(|| copy("host_errors.no_run"))?;
    let h = &server.tasks.running[given["run"].as_str().unwrap()];
    Ok(json!({"sid": sid, "task": h.task, "run": given["run"], "name": h.name, "by": h.by}))
}

/// chat, started by the run rid of the Bot sid: kept in its record (chats).
pub(crate) fn add_chat(server: &mut Server, rid: &str, sid: &str, chat: &str) {
    let Some(st) = server.tasks.stores.get_mut(sid) else {
        return;
    };
    let Some(run) = st.runs.get(rid) else { return };
    let mut chats = run["chats"].as_array().cloned().unwrap_or_default();
    chats.push(json!(chat));
    let chats = chats[chats.len().saturating_sub(CHATS_KEPT)..].to_vec();
    st.update(rid, &[("chats", json!(chats))]);
}

/// s, a chat a task's run started, at a turn's end: its Bot told, as a message from it.
pub(crate) fn chat_over(server: &mut Server, s: &mut Session, result: &Value, over: &str) {
    let came = s.meta["task_run"].clone();
    if !came.is_object() || truthy(&came["ended"]) || truthy(&came["told"]) {
        return;
    }
    let Some(bot) = text(&came["bot"]).map(str::to_owned) else {
        return;
    };
    let Server {
        tasks,
        sessions,
        dir,
        ..
    } = server;
    let Some(b) = sessions.get_mut(&bot) else {
        return;
    };
    let st = store(tasks, dir, b);
    let rid = py_str(&came["run"]);
    let said = if truthy(result) {
        py_str(result)
    } else {
        String::new()
    };
    let mut text = st.mask_str(&rid, said.trim());
    if text.is_empty() {
        text = copy("tasks.agent_said_nothing");
    }
    let over = if matches!(over, "finished" | "stopped" | "failed") {
        over
    } else {
        "failed"
    };
    if st.runs.contains_key(&rid) {
        st.log(
            &rid,
            "agent",
            &text,
            &[
                ("session", json!(s.session_id())),
                ("over", json!(over)),
                (
                    "error",
                    if over != "finished" {
                        json!(true)
                    } else {
                        Value::Null
                    },
                ),
            ],
        );
    }
    let mut pending = came["pending"].as_array().cloned().unwrap_or_default();
    pending.push(json!({"id": new_id(), "text": text, "over": over}));
    s.meta["task_run"]["pending"] = json!(pending);
    if over == "finished" {
        s.meta["task_run"]["ended"] = json!(true);
    }
    let _ = s.save(dir);
    telling(server, s.session_id());
}

/// What chats a task's run started had still to tell their Bots as the host last stopped: told now.
fn resume_told(server: &mut Server) {
    let cids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| s.meta["task_run"].is_object() && truthy(&s.meta["task_run"]["pending"]))
        .map(|(cid, _)| cid.clone())
        .collect();
    for cid in cids {
        telling(server, &cid);
    }
}

/// The chat cid's pending reports given its Bot, on a task of its own (one per chat).
fn telling(server: &mut Server, cid: &str) {
    if !server.tasks.tellers.insert(cid.to_owned()) {
        return;
    }
    let Some(host) = host_of(server) else {
        server.tasks.tellers.remove(cid);
        return;
    };
    let cid = cid.to_owned();
    tokio::spawn(async move {
        tell(&host, &cid).await;
        let mut server = host.lock().unwrap();
        server.tasks.tellers.remove(&cid);
        let more = server.sessions.get(&cid).is_some_and(|c| {
            c.meta["task_run"].is_object() && truthy(&c.meta["task_run"]["pending"])
        });
        if !server.stopped && more {
            telling(&mut server, &cid);
        }
    });
}

/// The chat cid's pending reports given its Bot, each as a message from cid, once the Bot's idle and no ask of its
/// tasks is waiting on it, oldest first.
async fn tell(host: &Host, cid: &str) {
    let (mut said, mut at, mut begun, mut retry): (
        BTreeSet<(String, String)>,
        Option<Value>,
        Instant,
        Option<Instant>,
    ) = (BTreeSet::new(), None, Instant::now(), None);
    loop {
        {
            let mut server = host.lock().unwrap();
            if server.stopped {
                return;
            }
            let dir = server.dir.clone();
            let Some(c) = server.sessions.get(cid).filter(|c| c.deleting.is_none()) else {
                return;
            };
            let came = c.meta["task_run"].clone();
            let pending = came["pending"].as_array().cloned().unwrap_or_default();
            if pending.is_empty() {
                return;
            }
            let bot = text(&came["bot"]).unwrap_or_default().to_owned();
            if server
                .sessions
                .get(&bot)
                .is_none_or(|b| b.deleting.is_some())
            {
                let c = server.sessions.get_mut(cid).unwrap();
                c.meta["task_run"]["pending"] = Value::Null;
                let _ = c.save(&dir);
                return;
            }
            let report = &pending[0];
            if Some(&report["id"]) != at.as_ref() {
                at = Some(report["id"].clone());
                begun = Instant::now();
                retry = None;
            }
            let free =
                retry.is_none_or(|r| Instant::now() >= r) && server.tasks.turns.insert(bot.clone());
            if free {
                let b = &server.sessions[&bot];
                let mut gave = false;
                if b.deleting.is_none() && !b.busy && b.meta["archived"] != true {
                    let c = &server.sessions[cid];
                    let sender = json!({"kind": "subagent", "name": c.listing(&dir)["title"].as_str().unwrap_or_default(),
                        "host": server.id(), "host_name": server.name(), "session": cid, "bot": bot,
                        "task": text(&came["task"]).unwrap_or_default(), "task_name": text(&came["name"]).unwrap_or_default(),
                        "run": text(&came["run"]).unwrap_or_default(), "over": text(&report["over"]).unwrap_or("finished")});
                    let value = json!({"type": "user", "uuid": report["id"], "message": {"role": "user", "content": report["text"]}});
                    let mut b = server.sessions.remove(&bot).unwrap();
                    let sent = sessions::take_input(&mut server, &mut b, value, sender.clone());
                    server.sessions.insert(bot.clone(), b);
                    match sent {
                        Err(e) => {
                            eprintln!("baude-server: telling {bot} what {cid} said: {e}");
                            let key = ("error".to_owned(), py_str(at.as_ref().unwrap()));
                            if said.insert(key) {
                                let note = say(
                                    "tasks.agent_not_told",
                                    &[
                                        ("bot", json!(bot_name(&server, &bot))),
                                        ("name", sender["name"].clone()),
                                        ("error", json!(e)),
                                    ],
                                );
                                said_on_run(&mut server, &bot, &came, &note);
                            }
                            retry = Some(Instant::now() + Duration::from_secs_f64(RETELL_S));
                        }
                        Ok(()) => {
                            let c = server.sessions.get_mut(cid).unwrap();
                            let rest: Vec<Value> = c.meta["task_run"]["pending"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter(|r| Some(&r["id"]) != at.as_ref())
                                .cloned()
                                .collect();
                            c.meta["task_run"]["pending"] = if rest.is_empty() {
                                Value::Null
                            } else {
                                json!(rest)
                            };
                            let _ = c.save(&dir);
                            gave = true;
                        }
                    }
                } else if begun.elapsed().as_secs_f64() > BUSY_SAID_S
                    && said.insert(("busy".to_owned(), py_str(at.as_ref().unwrap())))
                {
                    let title = server.sessions[cid].listing(&dir)["title"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let name = bot_name(&server, &bot);
                    let note = say(
                        "tasks.agent_waiting",
                        &[("bot", json!(name)), ("name", json!(title))],
                    );
                    said_on_run(&mut server, &bot, &came, &note);
                }
                server.tasks.turns.remove(&bot);
                if gave {
                    continue;
                }
            }
        }
        sleep(TICK).await;
    }
}

fn said_on_run(server: &mut Server, bot: &str, came: &Value, note: &str) {
    if let Some(st) = store_of(server, bot) {
        let rid = py_str(&came["run"]);
        if st.runs.contains_key(&rid) {
            st.log(&rid, "status", note, &[]);
        }
    }
}

fn bot_name(server: &Server, bot: &str) -> String {
    server
        .sessions
        .get(bot)
        .and_then(|b| text(&b.meta["bot"]["name"]).map(str::to_owned))
        .unwrap_or_else(|| "Bot".to_owned())
}

// ---------------------------------------------------------------------------------------------------------- due

/// Triggers due now fired: schedules come due; branches pushed to, looked at on a task of their own.
fn due(server: &mut Server) {
    crate::reports::deliver(server);
    if server
        .tasks
        .checked
        .is_none_or(|c| c.elapsed() >= taskvars::CHECK_S)
    {
        server.tasks.checked = Some(Instant::now());
        check_all(server);
    }
    let at = now();
    let sids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| {
            truthy(&s.meta["bot"]) && s.meta["archived"] != true && s.deleting.is_none()
        })
        .map(|(sid, _)| sid.clone())
        .collect();
    let mut looks = Vec::new();
    for sid in sids {
        let polled = server.tasks.polled.clone();
        let Some(st) = store_of(server, &sid) else {
            continue;
        };
        let mut fire = Vec::new();
        let mut changed_any = false;
        let mut new_polls = Vec::new();
        for task in st.tasks.iter_mut().filter(|t| !truthy(&t["paused"])) {
            let tid = py_str(&task["id"]);
            for t in task["triggers"].as_array_mut().into_iter().flatten() {
                if t["kind"] == "schedule" && !t["next"].is_null() {
                    if t["next"].as_f64().unwrap_or(f64::MAX) <= at {
                        let payload = json!({"time": iso_minutes(at)});
                        t["fired"] = json!(at);
                        t["next"] = json!(next_run(t, at));
                        changed_any = true;
                        fire.push((tid.clone(), t.clone(), payload));
                    }
                } else if t["kind"] == "git_push" {
                    let trid = py_str(&t["id"]);
                    let poll = t["poll_s"].as_f64().unwrap_or(POLL_S as f64);
                    let when = polled
                        .get(&(sid.clone(), trid.clone()))
                        .copied()
                        .unwrap_or(0.0)
                        + poll;
                    if when <= at {
                        looks.push((sid.clone(), tid.clone(), trid.clone(), t.clone()));
                        new_polls.push((sid.clone(), trid));
                    }
                }
            }
        }
        for key in new_polls {
            server.tasks.polled.insert(key, at);
        }
        for (tid, trigger, payload) in fire {
            let Some(mut s) = server.sessions.remove(&sid) else {
                continue;
            };
            let task = server.tasks.stores[&sid]
                .find(&json!(tid))
                .map(|i| server.tasks.stores[&sid].tasks[i].clone());
            let result = task.map(|task| {
                begin(
                    server,
                    &mut s,
                    &task,
                    Some(&trigger),
                    "schedule",
                    payload,
                    &json!({}),
                    Value::Null,
                    false,
                    None,
                    Vec::new(),
                )
            });
            server.sessions.insert(sid.clone(), s);
            let st = server.tasks.stores.get_mut(&sid).unwrap();
            if let Some(i) = st.find(&json!(tid))
                && let Some(t) = st.tasks[i]["triggers"]
                    .as_array_mut()
                    .and_then(|ts| ts.iter_mut().find(|t| t["id"] == trigger["id"]))
            {
                match result {
                    Some(Err(e)) => t["error"] = json!(e),
                    _ => {
                        t.as_object_mut().unwrap().shift_remove("error");
                    }
                }
            }
        }
        if changed_any && let Some(st) = server.tasks.stores.get(&sid) {
            st.save();
        }
    }
    if !looks.is_empty()
        && let Some(host) = host_of(server)
    {
        tokio::spawn(look(host, looks));
    }
}

/// Git push triggers' branches looked at, each moved since it was seen a run of its task.
async fn look(host: Host, looks: Vec<(String, String, String, Value)>) {
    for (sid, tid, trid, t) in looks {
        let t2 = t.clone();
        let got = tokio::task::spawn_blocking(move || pushed(&t2))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let (head, payload, err) = match got {
            Ok((head, payload)) => (json!(head), payload, None),
            Err(e) => (t["seen"].clone(), None, Some(cut(&e, 300))),
        };
        let mut server = host.lock().unwrap();
        if server.stopped || !server.sessions.contains_key(&sid) {
            continue;
        }
        let Some(st) = store_of(&mut server, &sid) else {
            continue;
        };
        let Some(i) = st.find(&json!(tid)) else {
            continue;
        };
        let task = st.tasks[i].clone();
        let Some(trig) = task["triggers"]
            .as_array()
            .and_then(|ts| ts.iter().find(|x| x["id"] == trid.as_str()))
        else {
            continue;
        };
        if trig["seen"] != t["seen"] {
            continue;
        }
        let going = server
            .tasks
            .running
            .values()
            .any(|h| h.sid == sid && h.task == tid);
        if payload.is_some() && going {
            continue;
        }
        if trig["seen"] != head || trig["error"] != json!(err) {
            let mut trig = trig.clone();
            trig["seen"] = head;
            match &err {
                Some(e) => trig["error"] = json!(e),
                None => {
                    trig.as_object_mut().unwrap().shift_remove("error");
                }
            }
            let mut result = Ok(Value::Null);
            if let Some(payload) = payload {
                trig["fired"] = json!(now());
                let mut s = server.sessions.remove(&sid).unwrap();
                result = begin(
                    &mut server,
                    &mut s,
                    &task,
                    Some(&trig),
                    "git_push",
                    payload,
                    &json!({}),
                    Value::Null,
                    false,
                    None,
                    Vec::new(),
                );
                server.sessions.insert(sid.clone(), s);
            }
            if let Err(e) = result {
                trig["error"] = json!(e);
            }
            let st = server.tasks.stores.get_mut(&sid).unwrap();
            if let Some(i) = st.find(&json!(tid))
                && let Some(slot) = st.tasks[i]["triggers"]
                    .as_array_mut()
                    .and_then(|ts| ts.iter_mut().find(|x| x["id"] == trid.as_str()))
            {
                *slot = trig;
            }
            st.save();
            server.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_the_scripts_sha256() {
        assert_eq!(version_of("echo hello from the task"), "5160a7f03f70");
    }

    #[test]
    fn numbers_are_read_as_python_reads_them() {
        assert_eq!(number_of("5").unwrap(), Some(json!(5)));
        assert_eq!(number_of(" 2.5 ").unwrap(), Some(json!(2.5)));
        assert_eq!(number_of("").unwrap(), None);
        assert!(number_of("nan").is_err());
        assert!(number_of("1_000").is_err());
        assert!(number_of("1e999").is_err());
    }

    #[test]
    fn a_command_is_quoted_as_shlex_joins_it() {
        assert_eq!(quote("/bin/sh"), "/bin/sh");
        assert_eq!(quote("/a b/c.sh"), "'/a b/c.sh'");
        assert_eq!(quote("it's"), "'it'\"'\"'s'");
    }

    #[test]
    fn times_are_said_in_the_runs_zone() {
        assert_eq!(at_offset(0.0, 0), "1970-01-01 00:00:00");
        assert_eq!(at_offset(1_765_000_000.5, 3600), "2025-12-06 06:46:40");
    }

    #[test]
    fn a_trigger_is_cleaned_as_python_cleans_it() {
        let t = clean_trigger(
            &json!({"kind": "schedule", "every": "15", "id": "s1"}),
            None,
            &[],
        )
        .unwrap();
        assert_eq!(t["every"], 15);
        assert_eq!(t["id"], "s1");
        assert!(clean_trigger(&json!({"kind": "schedule", "every": 2}), None, &[]).is_err());
        let t = clean_trigger(
            &json!({"kind": "schedule", "at": "7:05", "days": [0, 9]}),
            None,
            &[],
        )
        .unwrap();
        assert_eq!(t["at"], "07:05");
        assert_eq!(t["days"], json!([0]));
    }
}

// ------------------------------------------------------------------------------------------- task_output

/// The output files a chat's transcript names (a background task's start or end).
fn output_files(transcript: Option<&Path>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some(data) = transcript.and_then(|p| fs::read(p).ok()) else {
        return out;
    };
    let whole = &data[..data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)];
    let text = String::from_utf8_lossy(whole);
    for line in text.split('\n') {
        let mut rest = line;
        loop {
            let a = rest.find("Output is being written to: ");
            let b = rest.find("<output-file>");
            let (name, next) = match (a, b) {
                (Some(i), b) if b.is_none_or(|b| i < b) => {
                    let start = i + "Output is being written to: ".len();
                    let word: String = rest[start..]
                        .chars()
                        .take_while(|c| !c.is_whitespace())
                        .collect();
                    let end = start + word.len();
                    if word.is_empty() {
                        (String::new(), start)
                    } else {
                        (word.trim_end_matches('.').to_owned(), end)
                    }
                }
                (_, Some(i)) => {
                    let start = i + "<output-file>".len();
                    match rest[start..].find("</output-file>") {
                        Some(j) => (
                            rest[start..start + j].to_owned(),
                            start + j + "</output-file>".len(),
                        ),
                        None => (String::new(), start),
                    }
                }
                _ => break,
            };
            let name = name.trim();
            if !name.is_empty() {
                out.insert(name.to_owned());
            }
            rest = &rest[next..];
        }
    }
    out
}

/// task_output: the last part of a background task's output file, one its chat's transcript names, not any file.
pub(crate) fn task_output(server: &Server, conn: u64, msg: &Value) -> Value {
    let path = &msg["path"];
    let session = msg["session"]
        .as_str()
        .and_then(|sid| server.sessions.get(sid));
    if let Some(s) = session
        && server
            .connections
            .get(&conn)
            .is_some_and(|c| c.origin.is_some())
        && !server.allowed(conn, "manage_read", Some(s))
    {
        return crate::server::deny(msg, "manage_read");
    }
    let named = session.is_some_and(|s| {
        path.as_str()
            .is_some_and(|p| output_files(s.transcript(&server.dir).as_deref()).contains(p))
    });
    if !named {
        return reply(
            msg,
            "file",
            json!({"path": path, "error": "not a background task's output in that session"}),
        );
    }
    let p = PathBuf::from(path.as_str().unwrap());
    let limit = if truthy(&msg["limit"]) {
        py_int(&msg["limit"]).unwrap_or(4000)
    } else {
        4000
    };
    let n = limit.min(4 << 20).max(0) as u64;
    let got = (|| -> io::Result<(u64, Vec<u8>)> {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = fs::File::open(&p)?;
        let size = f.seek(SeekFrom::End(0))?;
        f.seek(SeekFrom::Start(size.saturating_sub(n)))?;
        let mut data = Vec::new();
        f.read_to_end(&mut data)?;
        Ok((size, data))
    })();
    match got {
        Ok((size, data)) => reply(
            msg,
            "file",
            json!({"path": path, "size": size, "truncated": size > n,
            "data": STANDARD.encode(&data)}),
        ),
        Err(e) => {
            let text = os_text(&e, None);
            let strerror = text
                .split_once("] ")
                .map_or(text.as_str(), |(_, s)| s)
                .to_owned();
            reply(msg, "file", json!({"path": path, "error": strerror}))
        }
    }
}
