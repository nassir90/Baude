//! A Bot's tasks (baudelib/tasks.py, docs/tasks-design.md): scripts its host keeps and runs, by hand or as one of
//! their triggers fires (a schedule; a git push to a branch of a repo on the host, seen by polling its head), each run
//! given its form filled, its Bot asked over the wire when the script can't decide or fails (task_ask), and kept
//! with its log. Scripts stay Python (sdk/python/baudetask.py): the daemon starts them.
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
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, Weak},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::digest;
use baude_wire::{Request, types as wire};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    time::sleep,
};

use crate::forms::{answered, clean_field, coerce, field_said};
use crate::imagehead;

use crate::{
    server::{Host, Server, error, refused, req_of},
    sessions,
    state::{
        Session, bot_dir, encode, expand, from_json, id, new_id, now, number, os_text, text, truthy,
        write_json_indented,
    },
    taskvars,
    wording::{say, say_with},
};

const TASKS_MAX: usize = 50;
use crate::forms::FIELDS_MAX;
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
const RUNTIMES: [&str; 3] = ["python", "shell", "bot"];
const PICTURE_MAX: usize = baude_wire::constants::IMAGE_BYTES_MAX as usize;
const VIDEO_MAX: usize = 20_000_000;
const TICK: Duration = Duration::from_millis(250);

/// What Baude's copy (schema/copy) says for key, with no arguments.
fn copy(key: &str) -> String {
    say(key, &[])
}

fn sender_name(name: &str) -> String {
    say_with("tasks.sender", &[("name", name.into())])
}

fn not_as_asked(wrong: &str) -> String {
    say_with("tasks.not_as_asked", &[("wrong", wrong.into())])
}

// ---------------------------------------------------------------------------------------------------- Python's ways

/// A value as Python's str() says it.
fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        other => crate::text::str_of(other),
    }
}

/// A value as Python's str() says it (for other modules).
pub(crate) fn text_of(value: &Value) -> String {
    py_str(value)
}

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
            .ok_or_else(|| "cannot convert non-finite float to integer".to_owned()),
        Value::String(s) => {
            let t = s.trim().replace('_', "");
            t.parse::<i64>()
                .map_err(|_| format!("invalid integer: {s:?}"))
        }
        other => Err(format!("expected an integer, got {other}")),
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
    crate::text::json_str(value)
}

// ------------------------------------------------------------------------------------------------- time of day

/// The host's clock, as its times of day are: its zone's name and how far ahead of UTC it is now (seconds).
pub(crate) fn clock() -> Value {
    let (zone, offset) = local(now() as i64);
    json!({"zone": zone, "offset": offset})
}

/// (the zone's name, its offset in seconds) at t.
fn local(t: i64) -> (String, i64) {
    crate::platform::local_zone_and_offset(t)
}

/// When a schedule t fires next after after: every's from after; at's the next time of day it's on (local).
/// When a schedule trigger is next due after after (a JSON trigger, as clean checks one a head gave).
fn next_run_given(t: &Value, after: f64) -> f64 {
    let days: Vec<i64> = t["days"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
    next_run_at(t["every"].as_i64(), t["at"].as_str(), &days, after)
}

/// When a kept schedule trigger is next due after after.
fn next_run(t: &KeptTrigger, after: f64) -> f64 {
    next_run_at(t.every, t.at.as_deref(), t.days.as_deref().unwrap_or_default(), after)
}

fn next_run_at(every: Option<i64>, at: Option<&str>, days: &[i64], after: f64) -> f64 {
    if let Some(every) = every.filter(|e| *e != 0) {
        return after + (every * 60) as f64;
    }
    let at = at.unwrap_or("09:00");
    let (hour, minute) = at.split_once(':').unwrap_or(("9", "0"));
    let (hour, minute): (i8, i8) = (hour.parse().unwrap_or(9), minute.parse().unwrap_or(0));
    let tz = jiff::tz::TimeZone::system();
    let base = crate::platform::local_zoned(after.floor() as i64).date();
    for ahead in 0..8i64 {
        let Ok(date) = base.checked_add(jiff::ToSpan::days(ahead)) else {
            continue;
        };
        let Ok(zoned) = date.at(hour, minute, 0, 0).to_zoned(tz.clone()) else {
            continue;
        };
        let when = zoned.timestamp().as_second() as f64;
        let weekday = i64::from(zoned.weekday().to_monday_zero_offset());
        if days.contains(&weekday) && when > after {
            return when;
        }
    }
    after + 86400.0
}

/// A local time as isoformat(timespec="minutes") says it.
fn iso_minutes(t: f64) -> String {
    let z = crate::platform::local_zoned(t.floor() as i64);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        z.year(),
        z.month(),
        z.day(),
        z.hour(),
        z.minute()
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
            _ => json!(next_run_given(&out, now())),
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
        return Err(say_with(
            "host_errors.stop_on_list",
            &[("n", STOP_ON_MAX.into()), ("chars", STOP_ON_LEN.into())],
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
/// A task as a head gives it (any of its fields: its set), checked and cleaned against the one it replaces.
fn clean(task: &Value, old: Option<&KeptTask>) -> Result<(KeptTask, Option<String>), String> {
    let (task, script) = clean_given(task, old.map(|o| json!(o)).as_ref())?;
    let task = serde_json::from_value(task).map_err(|e| format!("a task that isn't one: {e}"))?;
    Ok((task, script))
}

/// clean's checks, on the JSON a head gave (BaudeInternal#618: typed with the request's set).
fn clean_given(task: &Value, old: Option<&Value>) -> Result<(Value, Option<String>), String> {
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
    let names: BTreeSet<&str> = form.iter().map(|f| f.name.as_str()).collect();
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
                t["next"] = json!(next_run_given(t, at));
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
fn inline(r: &wire::RunTask, script: &str, waited: bool) -> Result<(KeptTask, Option<String>), String> {
    let name = r.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| copy("tasks.inline_name"));
    let asked = json!({"runtime": r.runtime, "script": script, "timeout_s": r.timeout_s,
                       "stop_on": r.stop_on, "name": name});
    let (mut task, script) = clean(&asked, None)?;
    task.id = INLINE.into();
    task.notify_failure = false;
    task.notify_exit = !waited;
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
    task: &KeptTask,
    payload: &Value,
    fills: Option<&BTreeMap<String, String>>,
    given: &Value,
) -> Result<(Value, Vec<String>), String> {
    let mut out = Map::new();
    let mut missing = Vec::new();
    for f in &task.form {
        let name = f.name.as_str();
        if let Some(v) = given.get(name) {
            out.insert(name.to_owned(), coerce(f, v)?);
        } else if let Some(v) = fills.and_then(|f| f.get(name)).and_then(|k| payload.get(k)) {
            out.insert(name.to_owned(), coerce(f, v)?);
        } else if let Some(v) = payload.get(name) {
            out.insert(name.to_owned(), coerce(f, v)?);
        } else if let Some(d) = &f.default {
            out.insert(name.to_owned(), d.clone());
        } else if f.required == Some(Some(true)) {
            let label = f
                .label
                .as_ref()
                .and_then(|o| o.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or(name);
            missing.push(label.to_owned());
        } else {
            out.insert(
                name.to_owned(),
                if f.r#type == wire::TaskFieldType::Bool {
                    json!(false)
                } else {
                    json!("")
                },
            );
        }
    }
    Ok((Value::Object(out), missing))
}

/// answered for a Bot with no answer_task tool: the JSON object in what it said.
fn in_reply(text: &str, form: &[wire::TaskField]) -> (Option<Value>, Option<String>) {
    let (start, end) = (text.find('{'), text.rfind('}'));
    let got = match (start, end) {
        (Some(s), Some(e)) if s < e => serde_json::from_str::<Value>(&text[s..=e]).ok(),
        _ => None,
    };
    match got {
        Some(got) if got.is_object() => match answered(&got, form) {
            Ok(values) => (Some(Value::Object(values.into_iter().collect())), None),
            Err(wrong) => (None, Some(wrong)),
        },
        _ => (None, Some("the answer has no JSON object".to_owned())),
    }
}

/// How an ask's to be answered, said to its Bot.
fn form_said(form: &[wire::TaskField], tool: bool) -> String {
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
            let sorted = crate::text::sort_keys(r);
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
        trigger["next"] = json!(next_run_given(&trigger, now()));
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
fn pushed(t: &KeptTrigger) -> Result<(String, Option<Value>), String> {
    let repo = t.repo.as_deref().unwrap_or_default();
    let branch = t.branch.as_deref().unwrap_or_default();
    let head = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
    )?;
    let Some(seen) = t.seen.as_deref().filter(|s| !s.is_empty() && *s != head) else {
        return Ok((head, None));
    };
    let said = git(repo, &["log", "-1", "--format=%an%x00%s", &head])?;
    let (author, message) = said.split_once('\0').unwrap_or((&said, ""));
    // (a push's event, as its run's payload has it)
    let payload = json!({"repo": repo, "branch": branch, "before": seen, "after": head, "commit": head,
        "author": author, "message": message});
    Ok((head, Some(payload)))
}

/// What a python or shell task's script is run with (its path after it); a bot task's is a turn.
fn runner(server: &mut Server, task: &KeptTask) -> Vec<String> {
    match task.runtime {
        wire::TaskRuntime::Python => vec![python_of(server), "-u".to_owned()],
        wire::TaskRuntime::Shell => vec!["/bin/sh".to_owned()],
        wire::TaskRuntime::Bot => Vec::new(),
    }
}

/// The Python a task's script runs on: python3 on PATH, as that Python says its own path (sys.executable).
pub(crate) fn python_of(server: &mut Server) -> String {
    server
        .tasks
        .python
        .clone()
        .unwrap_or_else(|| "python3".to_owned())
}

/// The Python found once as the host starts (before it takes connections, never under its lock).
fn find_python() -> String {
    std::env::var("BAUDE_PYTHON")
        .ok()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| {
            std::process::Command::new("python3")
                .args(["-c", "import sys; print(sys.executable)"])
                .stdin(Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "python3".to_owned())
        })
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
fn asked_head(name: &str, tid: &str, run: &KeptRun, error: &str) -> String {
    let offset = run.offset.unwrap_or(0);
    let started = Some(run.started).filter(|s| *s != 0.0);
    let ended = run.ended.filter(|e| *e != 0.0);
    let seconds = if ended.is_some() { run.seconds } else { started.map(|s| now() - s) };
    let at = |t: Option<f64>| t.map(|t| at_offset(t, offset));
    let rows: [(String, Option<String>); 8] = [
        (copy("tasks.asked_task"), Some(tid.to_owned())),
        (copy("tasks.asked_run"), Some(run.id.clone())),
        (copy("tasks.asked_started"), at(started)),
        (copy("tasks.asked_ended"), at(ended)),
        (
            copy("tasks.asked_duration"),
            seconds.map(|s| say_with("tasks.asked_seconds", &[("seconds", ((s * 10.0).round() / 10.0).into())])),
        ),
        (copy("tasks.asked_version"), run.version.clone()),
        (copy("tasks.asked_command"), run.command.clone()),
        (copy("tasks.asked_exit"), run.exit.map(|e| e.to_string())),
    ];
    let lines: Vec<String> = rows
        .iter()
        .filter_map(|(k, v)| Some((k, v.as_deref().filter(|v| !v.is_empty())?)))
        .map(|(k, v)| format!("| {k} | {} |", v.replace('|', "\\|").replace('\n', " ")))
        .collect();
    let kind = match error {
        "done" => "done",
        "" => "ask",
        _ => "error",
    };
    let head = say_with(
        "tasks.asked",
        &[("name", name.into()), ("error", kind.into())],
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
fn reap(run: &KeptRun, folder: &Path) {
    let Some(pgid) = run.pgid.filter(|p| *p > 1) else {
        return;
    };
    let mark = format!(
        "{}.",
        folder.join("scripts").join(run.version.as_deref().unwrap_or_default()).display()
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
        crate::platform::kill_group(pgid as u32);
    }
}

// ------------------------------------------------------------------------------------------------------ pictures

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
        return Err(say_with(
            "inbox.bad_name",
            &[("name", (py_str(&p["name"])).into())],
        ));
    };
    let bad = || say_with("inbox.bad_picture", &[("name", name.into())]);
    let given = match &p["data"] {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => return Err(bad()),
    };
    let data = STANDARD.decode(given.as_bytes()).map_err(|_| bad())?;
    let mime = imagehead::mime_of(&data).ok_or_else(bad)?;
    let limit = if mime == "video/mp4" {
        VIDEO_MAX
    } else {
        PICTURE_MAX
    };
    if data.len() > limit {
        return Err(say_with(
            "inbox.too_big",
            &[("name", name.into()), ("max", limit.into())],
        ));
    }
    let size = imagehead::size_of(&data, mime);
    Ok((
        json!({"name": name, "mime": mime, "size": data.len(), "width": size.map(|s| s.0),
            "height": size.map(|s| s.1)}),
        data,
    ))
}

// --------------------------------------------------------------------------------------------------------- Store

fn yes() -> bool {
    true
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A Bot's task as it's kept (tasks.json): what the wire's Task says, its script kept apart by its version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptTask {
    pub id: String,
    pub name: String,
    pub runtime: wire::TaskRuntime,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub form: Vec<wire::TaskField>,
    #[serde(default)]
    pub triggers: Vec<KeptTrigger>,
    #[serde(default)]
    pub variables: Vec<wire::TaskVariable>,
    #[serde(default)]
    pub bindings: BTreeMap<String, wire::TaskBinding>,
    /// (an older host's name for notify_failure)
    #[serde(default = "yes", alias = "fallback")]
    pub notify_failure: bool,
    #[serde(default)]
    pub notify_exit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_on: Vec<String>,
    #[serde(default)]
    pub paused: bool,
}

/// What starts a task, as it's kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptTrigger {
    pub id: String,
    pub kind: wire::TaskTriggerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_s: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fills: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One run of a task, as it's kept (runs/<id>.json).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptRun {
    pub id: String,
    pub task: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub trigger: Option<String>,
    pub kind: wire::TaskRunKind,
    /// Its trigger's event (a push's, a schedule's: any JSON its trigger had).
    #[serde(default)]
    pub payload: Option<Map<String, Value>>,
    /// Its form as filled (each field's value the JSON its type has).
    #[serde(default)]
    pub inputs: Option<Map<String, Value>>,
    pub status: wire::TaskRunStatus,
    pub started: f64,
    #[serde(default)]
    pub offset: Option<i64>,
    #[serde(default)]
    pub ended: Option<f64>,
    #[serde(default)]
    pub seconds: Option<f64>,
    #[serde(default)]
    pub exit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skips: Option<i64>,
    #[serde(default)]
    pub asks: Option<i64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub handed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_on: Option<wire::TaskRunStoppedOn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pgid: Option<i64>,
}

impl KeptRun {
    fn going(&self) -> bool {
        matches!(self.status, wire::TaskRunStatus::Running | wire::TaskRunStatus::Asking)
    }
}

/// One Bot's tasks, as they're kept in its folder (folder: <bot_dir>/tasks).
pub(crate) struct Store {
    pub folder: PathBuf,
    pub tasks: Vec<KeptTask>,
    pub runs: BTreeMap<String, KeptRun>,
    secrets: BTreeMap<String, Vec<String>>,
}

impl Store {
    fn open(folder: PathBuf) -> Self {
        #[derive(Deserialize)]
        struct Kept {
            #[serde(default)]
            tasks: Vec<Value>,
        }
        let kept: Kept = fs::read(folder.join("tasks.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or(Kept { tasks: vec![] });
        // (each read alone: one that isn't a task is left out, not the rest with it)
        let tasks: Vec<KeptTask> = kept
            .tasks
            .into_iter()
            .filter_map(|t| serde_json::from_value::<KeptTask>(t).ok())
            .filter(|t| !t.id.is_empty())
            .collect();
        let mut runs = BTreeMap::new();
        let dir = folder.join("runs");
        let mut names: Vec<String> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for n in names.iter().filter(|n| n.ends_with(".json")) {
            let Some(mut r) = fs::read(dir.join(n))
                .ok()
                .and_then(|text| serde_json::from_slice::<KeptRun>(&text).ok())
                .filter(|r| !r.id.is_empty())
            else {
                continue;
            };
            if r.going() {
                reap(&r, &folder);
                r.status = wire::TaskRunStatus::Stopped;
                r.ended = r.ended.filter(|e| *e != 0.0).or(Some(r.started));
                r.error = r.error.filter(|e| !e.is_empty()).or_else(|| Some(copy("tasks.host_stopped")));
            }
            runs.insert(r.id.clone(), r);
        }
        Self {
            folder,
            tasks,
            runs,
            secrets: BTreeMap::new(),
        }
    }

    fn save(&self) {
        let _ = write_json_indented(&self.folder.join("tasks.json"), &json!({"tasks": self.tasks}));
    }

    fn find(&self, tid: &str) -> Option<usize> {
        self.tasks.iter().position(|t| t.id == tid)
    }

    fn script_path(&self, task: &KeptTask) -> PathBuf {
        let ext = match task.runtime {
            wire::TaskRuntime::Python => "py",
            wire::TaskRuntime::Shell => "sh",
            wire::TaskRuntime::Bot => "md",
        };
        self.folder.join("scripts").join(format!("{}.{ext}", task.version))
    }

    fn put_script(&self, task: &KeptTask, script: &str) -> io::Result<()> {
        let path = self.script_path(task);
        if !path.exists() {
            crate::platform::mkdir_mode(path.parent().unwrap(), true, 0o700)?;
            crate::state::write_strict(&path, script.as_bytes(), None)?;
        }
        Ok(())
    }

    fn script(&self, task: &KeptTask) -> String {
        fs::read_to_string(self.script_path(task)).unwrap_or_default()
    }

    fn latest(&self, tid: Option<&str>, limit: usize) -> Vec<KeptRun> {
        let mut runs: Vec<&KeptRun> = self.runs.values().filter(|r| tid.is_none_or(|t| r.task == t)).collect();
        runs.sort_by(|a, b| b.started.total_cmp(&a.started));
        runs.into_iter().take(limit).cloned().collect()
    }

    /// A run with its secrets masked in what it shows.
    fn masked_run(&self, mut run: KeptRun) -> KeptRun {
        let Some(secrets) = self.secrets.get(&run.id).filter(|s| !s.is_empty()) else {
            return run;
        };
        let text = |t: String| mask_text(&t, secrets);
        let map = |m: Map<String, Value>| match masked(&Value::Object(m), secrets) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        run.name = run.name.map(text);
        run.error = run.error.map(text);
        run.inputs = run.inputs.map(map);
        run.payload = run.payload.map(map);
        if let Some(on) = run.stopped_on.as_mut() {
            on.pattern = mask_text(&on.pattern, secrets);
            on.line = mask_text(&on.line, secrets);
        }
        run
    }

    fn put_run(&mut self, run: KeptRun) {
        let run = self.masked_run(run);
        let rid = run.id.clone();
        let _ = write_json_indented(&self.folder.join("runs").join(format!("{rid}.json")), &run);
        let task = run.task.clone();
        self.runs.insert(rid, run);
        let mut mine: Vec<&KeptRun> = self.runs.values().filter(|r| r.task == task).collect();
        if mine.len() > RUNS_KEPT {
            mine.sort_by(|a, b| a.started.total_cmp(&b.started));
            let over = mine.len() - RUNS_KEPT;
            let old: Vec<String> = mine[..over].iter().filter(|r| !r.going()).map(|r| r.id.clone()).collect();
            self.drop_runs(&old);
            if task == INLINE {
                self.sweep();
            }
        }
    }

    fn drop_runs(&mut self, runs: &[String]) {
        for rid in runs {
            self.runs.remove(rid);
            self.secrets.remove(rid);
            for ext in ["json", "log"] {
                let _ = fs::remove_file(self.folder.join("runs").join(format!("{rid}.{ext}")));
            }
            let _ = fs::remove_dir_all(self.pictures_dir(rid));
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
            return Err(say_with("tasks.pictures_max", &[("n", PICTURES_KEPT.into())]));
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
                return Err(say_with("inbox.bad_picture", &[("name", original.into())]));
            }
            let (mut name, mut n) = (original.clone(), 1);
            while have.contains(&name) {
                n += 1;
                name = format!("{n}-{original}");
            }
            have.insert(name.clone());
            crate::platform::mkdir_mode(&folder, true, 0o700)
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

    fn forget(&mut self, tid: &str) {
        let old: Vec<String> = self
            .runs
            .values()
            .filter(|r| r.task == tid && !r.going())
            .map(|r| r.id.clone())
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
        used.extend(self.runs.values().filter_map(|r| r.version.clone()));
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
            return Err(say_with("host_errors.secrets_max", &[("n", SECRETS_MAX.into())]));
        }
        let mut all = [have, new].concat();
        all.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
        self.secrets.insert(rid.to_owned(), all);
        if let Some(run) = self.runs.get(rid).cloned() {
            self.put_run(run);
        }
        Ok(true)
    }

    fn mask_form(&self, rid: &str, form: &[wire::TaskField]) -> Vec<wire::TaskField> {
        if self.secrets.get(rid).is_none_or(Vec::is_empty) {
            return form.to_vec();
        }
        form.iter()
            .map(|f| {
                let mut f = f.clone();
                if let Some(Some(l)) = &f.label {
                    f.label = Some(Some(self.mask_str(rid, l)));
                }
                if let Some(d) = &f.default {
                    f.default = Some(self.mask(rid, d));
                }
                if let Some(Some(cs)) = &f.choices {
                    f.choices = Some(Some(cs.iter().map(|c| self.mask_str(rid, c)).collect()));
                }
                f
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
        let _ = crate::platform::mkdir_mode(path.parent().unwrap(), true, 0o700);
        let mut opts = fs::OpenOptions::new();
        opts.append(true).create(true);
        crate::platform::open_mode(&mut opts, 0o666);
        if let Ok(mut f) = opts.open(&path) {
            let _ = f.write_all(format!("{}\n", crate::text::json_str(&line)).as_bytes());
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

    /// The run rid changed by how, and kept.
    fn update(&mut self, rid: &str, how: impl FnOnce(&mut KeptRun)) -> KeptRun {
        let mut run = self.runs.get(rid).cloned().unwrap_or_default();
        how(&mut run);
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
    stopped_on: Option<wire::TaskRunStoppedOn>,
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
    form: Vec<wire::TaskField>,
    answered: bool,
    values: Value,
    refused: Option<String>,
    queued: bool,
}

/// Every Bot's tasks on a host: read and set over the wire, run as they're asked for or due.
#[derive(Default)]
pub(crate) struct Tasks {
    pub host: Weak<crate::ownwatch::ServerLock>,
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
static LISTED: Mutex<BTreeMap<String, (Vec<String>, Vec<wire::SessionTaskRunsItem>)>> =
    Mutex::new(BTreeMap::new());

/// (task_asks, task_runs) of a chat, as its listing has them.
pub(crate) fn listed(sid: &str, bot: bool) -> (Vec<String>, Vec<wire::SessionTaskRunsItem>) {
    if !bot {
        return (Vec::new(), Vec::new());
    }
    LISTED
        .lock()
        .unwrap()
        .get(sid)
        .cloned()
        .unwrap_or_default()
}

fn changed(server: &mut Server) {
    server.dirty = true;
    publish(&server.tasks);
}

fn publish(tasks: &Tasks) {
    let mut out: BTreeMap<String, (Vec<String>, Vec<wire::SessionTaskRunsItem>)> = BTreeMap::new();
    let mut runs: BTreeMap<&str, Vec<(f64, wire::SessionTaskRunsItem)>> = BTreeMap::new();
    for (rid, r) in &tasks.running {
        runs.entry(&r.sid).or_default().push((
            r.started,
            wire::SessionTaskRunsItem {
                run: Some(rid.clone()),
                task: Some(r.task.clone()),
                name: Some(r.name.clone()),
                started: Some(Some(number(r.started))),
                asking: Some(r.asking > 0),
                ..Default::default()
            },
        ));
    }
    for (sid, mut list) in runs {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.entry(sid.to_owned()).or_default().1 = list.into_iter().map(|(_, item)| item).collect();
    }
    for (sid, keys) in &tasks.waiting {
        let asks: Vec<String> = keys
            .iter()
            .filter_map(|k| tasks.waits.get(k))
            .filter(|w| w.live && !w.said.is_empty())
            .map(|w| w.said.clone())
            .collect();
        if !asks.is_empty() {
            out.entry(sid.clone()).or_default().0 = asks;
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
    let python = find_python();
    {
        let mut server = host.lock().unwrap();
        server.tasks.python = Some(python);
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
    if !s.meta.routines.is_empty() {
        let routines = std::mem::take(&mut s.meta.routines);
        for r in routines.iter().filter(|r| r.is_object()) {
            let (task, prompt) = from_routine(r);
            let Ok(task) = serde_json::from_value::<KeptTask>(task) else {
                continue;
            };
            if st.find(&task.id).is_none() && st.tasks.len() < TASKS_MAX {
                let _ = st.put_script(&task, &prompt);
                st.tasks.push(task);
            }
        }
        st.save();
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

/// A task as the wire shows it: its warnings, its last run, when it's next due, and its script if asked for.
fn shown(tasks: &Tasks, st: &Store, task: &KeptTask, script: bool) -> wire::Task {
    // (the kept task has the wire's field names: retyped, then what's worked out added)
    let mut out: wire::Task = from_json(task);
    out.fallback = Some(Some(task.notify_failure));
    if let Some(warned) = tasks.warned.get(&(st.folder.clone(), task.id.clone())) {
        let warned: BTreeMap<String, String> =
            warned.iter().filter(|(k, _)| task.bindings.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !warned.is_empty() {
            out.warnings = Some(Some(warned));
        }
    }
    out.last = Some(st.latest(Some(&task.id), 1).first().map(KeptRun::shown));
    let next = task
        .triggers
        .iter()
        .filter(|t| t.kind == wire::TaskTriggerKind::Schedule)
        .filter_map(|t| t.next.filter(|n| *n != 0.0))
        .reduce(f64::min);
    out.next = Some(next.filter(|_| !task.paused).map(number));
    if script {
        out.script = Some(Some(st.script(task)));
    }
    out
}

impl KeptRun {
    fn shown(&self) -> wire::TaskRun {
        from_json(self)
    }
}

fn listing(tasks: &Tasks, st: &Store, sid: &str, saved: Option<String>) -> wire::TasksReply {
    wire::TasksReply {
        session: sid.to_owned(),
        tasks: Some(st.tasks.iter().map(|t| shown(tasks, st, t, false)).collect()),
        inline: Some(st.latest(Some(INLINE), INLINE_LISTED).iter().map(KeptRun::shown).collect()),
        clock: Some(from_json(clock())),
        saved: saved.map(Some),
        ..Default::default()
    }
}

/// Is a request one of a Bot's tasks' requests on a chat (handled here)?
pub(crate) fn takes(request: &Request) -> bool {
    matches!(
        request,
        Request::Tasks(_)
            | Request::TaskGet(_)
            | Request::RunTask(_)
            | Request::TaskRunGet(_)
            | Request::TaskStop(_)
            | Request::AnswerTask(_)
            | Request::TaskBind(_)
            | Request::TaskChoices(_)
    )
}

/// Is a chat's task request a read (manage_read), not a write?
pub(crate) fn reads(request: &Request) -> bool {
    match request {
        Request::TaskGet(_) | Request::TaskRunGet(_) | Request::TaskChoices(_) => true,
        Request::Tasks(t) => t.set.is_none() && t.delete.is_none(),
        _ => false,
    }
}

/// A Bot's tasks' request on its chat s (removed from the server's sessions as it's answered).
pub(crate) fn session_op(server: &mut Server, conn: u64, request: &Request, msg: &Value, s: &mut Session) -> Value {
    let req = Some(request.req().cloned());
    let result = match request {
        Request::TaskBind(b) => bind(server, s, b, req),
        Request::TaskChoices(c) => choices(server, conn, s, c, req),
        Request::AnswerTask(_) => {
            if s.meta.bot.is_none() {
                Err(copy("host_errors.tasks_bot_only"))
            } else {
                answer(server, s, msg, req)
            }
        }
        _ => {
            let by = server
                .connections
                .get(&conn)
                .and_then(|c| c.origin.as_ref())
                .map(|o| json!({"id": o.member, "verified": o.verified}));
            task_op(server, s, request, by.unwrap_or(Value::Null), req)
        }
    };
    result.unwrap_or_else(|e| error(msg, e))
}

/// A task as task and task_bind answer it: with its latest runs.
fn task_reply(server: &Server, sid: &str, task: &KeptTask, script: bool, req: Req) -> Value {
    let st = &server.tasks.stores[sid];
    encode(wire::TaskReply {
        req,
        session: sid.to_owned(),
        task: Some(shown(&server.tasks, st, task, script)),
        runs: Some(st.latest(Some(&task.id), RUNS_SHOWN).iter().map(KeptRun::shown).collect()),
        clock: Some(from_json(clock())),
        ..Default::default()
    })
}

type Req = Option<Option<baude_wire::Integer>>;

/// tasks, task, run_task, task_run, task_stop for the Bot s.
fn task_op(server: &mut Server, s: &mut Session, request: &Request, by: Value, req: Req) -> Result<Value, String> {
    if s.meta.bot.is_none() {
        return Err(copy("host_errors.tasks_bot_only"));
    }
    let sid = s.session_id().to_owned();
    let dir = server.dir.clone();
    store(&mut server.tasks, &dir, s);
    match request {
        Request::Tasks(t) => {
            let mut saved = None;
            if let Some(gone) = &t.delete {
                let rids: Vec<String> = server
                    .tasks
                    .running
                    .iter()
                    .filter(|(_, h)| h.sid == sid && h.task == *gone)
                    .map(|(rid, _)| rid.clone())
                    .collect();
                for rid in rids {
                    stop(server, &rid, &copy("task_notes.stopped"));
                }
                let st = server.tasks.stores.get_mut(&sid).unwrap();
                st.tasks.retain(|x| x.id != *gone);
                st.forget(gone);
            } else if let Some(given) = &t.set {
                // (a task as a head gives it: any of its fields, checked and cleaned by clean)
                let given = Value::Object(given.clone().into_iter().collect());
                let st = server.tasks.stores.get_mut(&sid).unwrap();
                let old = given["id"].as_str().and_then(|id| st.find(id)).map(|i| st.tasks[i].clone());
                if old.is_none() && st.tasks.len() >= TASKS_MAX {
                    return Err(copy("host_errors.task_limit"));
                }
                let (task, script) = clean(&given, old.as_ref())?;
                if let Some(script) = &script {
                    st.put_script(&task, script).map_err(|e| os_text(&e, None))?;
                }
                saved = Some(task.id.clone());
                match st.tasks.iter_mut().find(|x| x.id == task.id) {
                    Some(kept) => *kept = task,
                    None => st.tasks.push(task),
                }
            }
            if t.set.is_some() || t.delete.is_some() {
                server.tasks.stores[&sid].save();
                changed(server);
            }
            let st = &server.tasks.stores[&sid];
            Ok(encode(wire::TasksReply { req, ..listing(&server.tasks, st, &sid, saved) }))
        }
        Request::TaskGet(g) => {
            let st = &server.tasks.stores[&sid];
            let Some(i) = st.find(&g.id) else {
                return Err(copy("host_errors.no_task"));
            };
            let task = st.tasks[i].clone();
            Ok(task_reply(server, &sid, &task, g.script == Some(true), req))
        }
        Request::RunTask(r) => {
            let waited = r.waited.flatten() == Some(true);
            let (task, script, stop_on) = if let Some(script) = &r.script {
                if s.meta.archived {
                    return Err(copy("host_errors.no_task"));
                }
                let (task, script) = inline(r, script, waited)?;
                (task, script, Vec::new())
            } else {
                let stop_on = clean_stop_on(&json!(r.stop_on))?;
                let st = &server.tasks.stores[&sid];
                let Some(i) = r.id.as_deref().and_then(|id| st.find(id)).filter(|_| !s.meta.archived) else {
                    return Err(copy("host_errors.no_task"));
                };
                (st.tasks[i].clone(), None, stop_on)
            };
            let inputs = Value::Object(r.inputs.clone().unwrap_or_default().into_iter().collect());
            let run = begin(server, s, &task, None, wire::TaskRunKind::Manual, Value::Null, &inputs, by, waited, script, stop_on)?;
            Ok(encode(wire::TaskStarted { req, session: sid, run: run.shown(), ..Default::default() }))
        }
        Request::TaskRunGet(_) | Request::TaskStop(_) => {
            let (rid, pictures) = match request {
                Request::TaskRunGet(g) => (g.run.clone(), g.pictures.flatten() == Some(true)),
                Request::TaskStop(t) => (t.run.clone(), false),
                _ => unreachable!(),
            };
            if !server.tasks.stores[&sid].runs.contains_key(&rid) {
                return Err(copy("host_errors.no_run"));
            }
            if matches!(request, Request::TaskStop(_)) {
                stop(server, &rid, &copy("task_notes.stopped"));
            }
            let st = &server.tasks.stores[&sid];
            Ok(encode(wire::TaskRunReply {
                req,
                session: sid.clone(),
                run: st.runs[&rid].shown(),
                // (each line as its run wrote it: its log's lines are the wire's TaskLogLine)
                log: Some(st.read_log(&rid, LOG_SHOWN).into_iter().map(from_json).collect()),
                bot: Some(s.meta.bot_name().map(str::to_owned)),
                pictures: pictures.then(|| st.pictures(&rid).into_iter().map(from_json).collect()),
                ..Default::default()
            }))
        }
        _ => Err(copy("host_errors.no_task")),
    }
}

/// task_bind for the Bot s: one of a task's variables bound (or not), and looked at at once for its warning.
fn bind(server: &mut Server, s: &mut Session, b: &wire::TaskBind, req: Req) -> Result<Value, String> {
    if s.meta.bot.is_none() {
        return Err(copy("host_errors.tasks_bot_only"));
    }
    let sid = s.session_id().to_owned();
    let dir = server.dir.clone();
    let st = store(&mut server.tasks, &dir, s);
    let Some(i) = st.find(&b.id) else {
        return Err(copy("host_errors.no_task"));
    };
    let task = &mut st.tasks[i];
    if !task.variables.iter().any(|v| v.name == b.name) {
        return Err(copy("tasks.no_variable"));
    }
    match b.binding.clone().flatten().and_then(|given| taskvars::clean_binding(&json!(given))) {
        None => {
            task.bindings.remove(&b.name);
        }
        Some(clean) => {
            if let Ok(clean) = serde_json::from_value(clean) {
                task.bindings.insert(b.name.clone(), clean);
            }
        }
    }
    let task = task.clone();
    st.save();
    server.dirty = true;
    let folder = st.folder.clone();
    look_at(server, &folder, &task);
    let st = &server.tasks.stores[&sid];
    let task = st.find(&task.id).map_or(task, |i| st.tasks[i].clone());
    Ok(task_reply(server, &sid, &task, false, req))
}

/// task_choices for the Bot s: what a variable of its type could be bound to here.
fn choices(server: &mut Server, conn: u64, s: &Session, c: &wire::TaskChoices, req: Req) -> Result<Value, String> {
    let kind = serde_json::to_value(c.r#type).ok().and_then(|k| k.as_str().map(str::to_owned)).unwrap_or_default();
    if s.meta.bot.is_none() {
        return Err(copy("host_errors.tasks_bot_only"));
    }
    let allowed = taskvars::needs(&kind).is_none_or(|need| server.allowed(conn, need, None));
    let got = if allowed {
        let mut lists = std::mem::take(&mut server.tasks.lists);
        let got = taskvars::choices(&mut lists, server, &kind);
        server.tasks.lists = lists;
        got
    } else {
        Vec::new()
    };
    Ok(encode(wire::TaskChoicesReply {
        req,
        session: s.session_id().to_owned(),
        r#type: Some(kind),
        choices: Some(got.into_iter().map(from_json).collect()),
        ..Default::default()
    }))
}

/// task's bound variables looked at now: their warnings, kept and given back; heads told if they changed.
fn look_at(server: &mut Server, folder: &Path, task: &KeptTask) -> BTreeMap<String, String> {
    let mut lists = std::mem::take(&mut server.tasks.lists);
    let said = taskvars::warnings(server, &mut lists, task);
    server.tasks.lists = lists;
    let key = (folder.to_owned(), task.id.clone());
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
            s.meta.bot.is_some() && !s.meta.archived && s.deleting.is_none()
        })
        .map(|(sid, _)| sid.clone())
        .collect();
    let mut todo = Vec::new();
    for sid in sids {
        if let Some(st) = store_of(server, &sid) {
            for t in st.tasks.iter().filter(|t| !t.bindings.is_empty()) {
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
    task: &KeptTask,
    trigger: Option<&KeptTrigger>,
    kind: wire::TaskRunKind,
    payload: Value,
    given: &Value,
    by: Value,
    waited: bool,
    script: Option<String>,
    stop_on: Vec<String>,
) -> Result<KeptRun, String> {
    let sid = s.session_id().to_owned();
    let started_by = json!(s.meta.started_by);
    let dir = server.dir.clone();
    store(&mut server.tasks, &dir, s);
    let empty = json!({});
    let (inputs, missing) = if task.id == INLINE {
        (loose(given), Vec::new())
    } else {
        fill(task, if payload.is_null() { &empty } else { &payload }, trigger.and_then(|t| t.fills.as_ref()), given)?
    };
    if !missing.is_empty() {
        return Err(say_with("tasks.missing", &[("fields", (missing.join(", ")).into())]));
    }
    let at = now();
    let runner = runner(server, task);
    let st = server.tasks.stores.get_mut(&sid).unwrap();
    let path = st.script_path(task);
    let command = (!runner.is_empty()).then(|| {
        runner
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(path.to_string_lossy().as_ref()))
            .map(quote)
            .collect::<Vec<_>>()
            .join(" ")
    });
    let mut texts: Vec<String> = Vec::new();
    for p in task.stop_on.iter().filter(|p| !p.is_empty()).cloned().chain(stop_on) {
        if !texts.contains(&p) {
            texts.push(p);
        }
    }
    let mut run = KeptRun {
        id: uuid::Uuid::new_v4().simple().to_string()[..16].to_owned(),
        task: task.id.clone(),
        name: Some(task.name.clone()),
        version: Some(task.version.clone()),
        trigger: trigger.map(|t| t.id.clone()),
        kind,
        payload: payload.as_object().filter(|p| !p.is_empty()).cloned(),
        inputs: inputs.as_object().cloned(),
        status: wire::TaskRunStatus::Running,
        started: at,
        offset: Some(local(at as i64).1),
        asks: Some(0),
        command,
        stop_on: texts.clone(),
        ..Default::default()
    };
    let tid = task.id.clone();
    if tid != INLINE && server.tasks.running.values().any(|h| h.sid == sid && h.task == tid) {
        let st = server.tasks.stores.get_mut(&sid).unwrap();
        let last = st.latest(Some(&tid), 1).into_iter().next();
        if let Some(last) = last.filter(|l| {
            l.status == wire::TaskRunStatus::Skipped && l.kind == kind && l.trigger == run.trigger
        }) {
            let n = last.skips.unwrap_or(1) + 1;
            return Ok(st.update(&last.id, |r| {
                r.skips = Some(n);
                r.ended = Some(at);
                r.error = Some(say_with("tasks.still_running_n", &[("n", n.into())]));
            }));
        }
        run.status = wire::TaskRunStatus::Skipped;
        run.ended = Some(at);
        run.seconds = Some(0.0);
        run.error = Some(copy("tasks.still_running"));
        st.put_run(run.clone());
        return Ok(run);
    }
    let st = server.tasks.stores.get_mut(&sid).unwrap();
    if let Some(script) = &script {
        st.put_script(task, script).map_err(|e| os_text(&e, None))?;
    }
    st.put_run(run.clone());
    let token = hex::encode(uuid::Uuid::new_v4().as_bytes());
    server.tasks.running.insert(
        run.id.clone(),
        Held {
            sid: sid.clone(),
            task: tid,
            name: task.name.clone(),
            pid: None,
            started: at,
            token: token.clone(),
            stop: None,
            by: if kind == wire::TaskRunKind::Manual { by } else { started_by },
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
async fn go(host: Host, sid: String, task: KeptTask, run: KeptRun, token: String) {
    let rid = run.id.clone();
    let said = {
        let mut server = host.lock().unwrap();
        warn(&mut server, &sid, &task, &rid)
    };
    let runtime_bot = task.runtime == wire::TaskRuntime::Bot;
    let (code, error) = if runtime_bot {
        let script = {
            let mut server = host.lock().unwrap();
            store_of(&mut server, &sid).map(|st| st.script(&task)).unwrap_or_default()
        };
        let (_text, failed, _values) = ask(&host, &rid, script, &task.name, Vec::new(), false, None, false).await;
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
        let Some(st) = store_of(&mut server, &sid) else {
            server.tasks.running.remove(&rid);
            changed(&mut server);
            return;
        };
        let error = error.map(|e| st.mask_str(&rid, &e));
        let hand = (error.is_some() && stopped.is_none() || on.is_some())
            && task.notify_failure
            && !runtime_bot
            && !st.runs.get(&rid).is_some_and(|r| r.handed);
        let told = (error.is_none() && stopped.is_none() || task.id == INLINE) && task.notify_exit && !runtime_bot && !waited;
        let ended = now();
        let status = if stopped.is_some() {
            wire::TaskRunStatus::Stopped
        } else if error.is_some() {
            wire::TaskRunStatus::Failed
        } else {
            wire::TaskRunStatus::Done
        };
        let why = stopped.clone().or(error.clone());
        st.update(&rid, |r| {
            r.status = status;
            r.ended = Some(ended);
            r.seconds = Some(round3(ended - run.started));
            r.exit = code.map(i64::from);
            r.error = why.clone();
            r.handed |= hand;
            if on.is_some() {
                r.stopped_on = on.clone();
            }
        });
        hand_text = hand.then(|| {
            let tail = st
                .read_log(&rid, 40)
                .iter()
                .map(|x| format!("{}: {}", py_str(&x["kind"]), py_str(&x["text"])))
                .collect::<Vec<_>>()
                .join("\n");
            say_with("tasks.handed", &[("error", why.clone().unwrap_or_default().into()), ("log", tail.into())])
        });
        server.tasks.running.remove(&rid);
        server.tasks.polled.retain(|k, _| k.0 != sid);
        crate::inbox::run_over(&mut server, &rid);
        let said_status = serde_json::to_value(status).ok().and_then(|s| s.as_str().map(str::to_owned)).unwrap_or_default();
        eprintln!(
            "baude-server: task {:?} of {sid}: {said_status}{}",
            task.name,
            error.as_ref().map(|e| format!(" ({e})")).unwrap_or_default()
        );
        changed(&mut server);
        if hand_text.is_none() && told {
            notify(&mut server, &sid, &task, &rid);
        }
    }
    if let Some(text) = hand_text {
        let handed = Some((sid.clone(), task.id.clone()));
        let _ = ask(&host, &rid, text, &task.name, Vec::new(), true, handed, false).await;
    }
}

/// A run's task's bound variables looked at as it starts: each that isn't there now a warning in its log.
fn warn(server: &mut Server, sid: &str, task: &KeptTask, rid: &str) -> BTreeMap<String, String> {
    if task.bindings.is_empty() {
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
                &say_with("tasks.variable_warning", &[("name", name.into()), ("warning", w.into())]),
                &[("variable", json!(name))],
            );
        }
    }
    said
}

/// What a run that finished says to its Bot: the head and table, that nothing's asked, then its last say(), else
/// the end of its output.
fn finished_text(st: &Store, task: &KeptTask, rid: &str) -> String {
    // (its log's lines, as they're kept: TaskLogLine's)
    let log: Vec<Value> = st
        .read_log(rid, 200)
        .into_iter()
        .filter(|x| matches!(x["kind"].as_str(), Some("say" | "out" | "err")))
        .collect();
    let said: Vec<&Value> = log.iter().filter(|x| x["kind"] == "say").collect();
    let end = if let Some(last) = said.last() {
        say_with("tasks.finished_said", &[("text", (tail(&py_str(&last["text"]), ENDING_MAX)).into())])
    } else if !log.is_empty() {
        let lines: Vec<String> = log[log.len().saturating_sub(LOG_ENDING)..].iter().map(|x| py_str(&x["text"])).collect();
        say_with("tasks.finished_output", &[("text", (tail(&lines.join("\n"), ENDING_MAX)).into())])
    } else {
        String::new()
    };
    let run = &st.runs[rid];
    let error = run.error.as_deref().filter(|e| !e.is_empty()).unwrap_or("done");
    [asked_head(&task.name, &task.id, run, error), copy("tasks.finished"), end]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A finished run's Bot told (not an ask): kept as the Bot's one notice of the task till it's idle.
fn notify(server: &mut Server, sid: &str, task: &KeptTask, rid: &str) {
    let Some(st) = server.tasks.stores.get(sid) else {
        return;
    };
    if !st.runs.contains_key(rid) {
        return;
    }
    let text = finished_text(st, task, rid);
    let sender = json!({"kind": "host", "name": sender_name(&task.name), "host": server.id(),
        "host_name": server.name(), "session": sid, "task": task.id, "run": rid});
    let key = format!("task:{}", if task.id == INLINE { rid } else { task.id.as_str() });
    crate::reports::add(server, sid, &text, sender, Some(key));
}

/// A python or shell task's script run: (its exit code, why it failed or None).
async fn run_script(
    host: &Host,
    sid: &str,
    task: &KeptTask,
    run: &KeptRun,
    token: &str,
    said: &BTreeMap<String, String>,
) -> Result<(Option<i32>, Option<String>), String> {
    let rid = run.id.clone();
    let timeout_s = task.timeout_s.unwrap_or(TIMEOUT_S) as f64;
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
            .map(|s| PathBuf::from(&s.meta.cwd))
            .filter(|c| c.is_dir())
            .unwrap_or(st_folder);
        let bot = bot_of(&server, &json!({"run": rid, "token": token}));
        let bot_json = dumps(&bot);
        // (the SDK's place since the Python sunset; an older checkout's, baudelib/script, else)
        let script_dir = [server.checkout.join("sdk/python"), server.checkout.join("baudelib/script")]
            .into_iter()
            .find(|d| d.is_dir())
            .unwrap_or_else(|| server.checkout.join("sdk/python"));
        let python_path = match std::env::var("PYTHONPATH").ok().filter(|p| !p.is_empty()) {
            Some(p) => format!("{}:{p}", script_dir.display()),
            None => script_dir.display().to_string(),
        };
        let held = server.tasks.running.get(&rid);
        if held.is_none_or(|h| h.stop.is_some()) {
            return Ok((None, None));
        }
        let inputs = run.inputs.clone().unwrap_or_default();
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
            .env("BAUDE_TASK_INPUTS", dumps(&Value::Object(inputs.clone())))
            .env("BAUDE_TASK_PAYLOAD", dumps(&Value::Object(run.payload.clone().unwrap_or_default())))
            .env("BAUDE_TASK_NAME", &task.name)
            .env("BAUDE_WIRE_VERSION", baude_wire::constants::VERSION.to_string())
            .env("BAUDE_TASK_VARS", dumps(&taskvars::for_script(task, said)))
            .env("PYTHONPATH", python_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &inputs {
            command.env(format!("BAUDE_IN_{}", k.to_uppercase()), v.as_str().map_or_else(|| dumps(v), str::to_owned));
        }
        // (start_new_session: its own session and process group, killed as one)
        crate::platform::detach_session_tokio(&mut command);
        let child = command.spawn().map_err(|e| {
            let missing = if cwd.is_dir() { Path::new(&runner[0]) } else { cwd.as_path() };
            os_text(&e, Some(missing))
        })?;
        let pid = child.id().unwrap_or(0);
        if let Some(h) = server.tasks.running.get_mut(&rid) {
            h.pid = Some(pid);
        }
        if let Some(st) = server.tasks.stores.get_mut(sid) {
            st.update(&rid, |r| {
                r.pid = Some(pid.into());
                r.pgid = Some(pid.into());
            });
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
        timed_out.then(|| say_with("tasks.timed_out", &[("seconds", task.timeout_s.into())]))
    } else if code == Some(0) {
        None
    } else {
        Some(say_with(
            "tasks.exited",
            &[("code", code.map_or("None".into(), |c| c.into()))],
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
    crate::platform::exit_code(status).unwrap_or(0)
}

/// A script's process group told to stop, then, GRACE on, killed (its script gone by then or not).
async fn kill(child: &mut tokio::process::Child, pid: i32) {
    if pid <= 0 {
        return;
    }
    let pid = pid as u32;
    crate::platform::terminate_group(pid);
    let _ = tokio::time::timeout(GRACE, child.wait()).await;
    let end = Instant::now() + GRACE;
    while Instant::now() < end {
        if !crate::platform::group_alive(pid) {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
    crate::platform::kill_group(pid);
    let _ = child.start_kill();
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
        h.stopped_on = Some(wire::TaskRunStoppedOn {
            pattern: hit,
            kind: from_json(kind),
            line: cut(&said, STOP_ON_SEEN),
        });
    }
    stop(
        server,
        rid,
        &say_with(
            "tasks.stopped_on",
            &[("line", (cut(&said, ENDING_MAX)).into())],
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
        crate::platform::terminate_group(pid);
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
pub(crate) fn blocking(server: &Server) -> Vec<wire::RestartBlocker> {
    server
        .tasks
        .running
        .iter()
        .map(|(rid, r)| wire::RestartBlocker {
            kind: wire::RestartBlockerKind::Task,
            session: Some(r.sid.clone()),
            task: Some(r.task.clone()),
            run: Some(rid.clone()),
            name: r.name.clone(),
            waiting: (r.asking > 0).then_some(true),
            what: Some(if r.asking > 0 {
                copy("tasks.waiting_input")
            } else {
                copy("tasks.task_running")
            }),
            ..Default::default()
        })
        .collect()
}

/// Does the host have tasks to keep it running (a run going, a trigger to fire)?
pub(crate) fn keeps_host(server: &Server) -> bool {
    !server.tasks.running.is_empty()
        || server.sessions.values().any(|s| {
            s.meta.bot.is_some()
                && !s.meta.archived
                && server.tasks.stores.get(s.session_id()).is_some_and(|st| {
                    st.tasks.iter().any(|t| {
                        !t.paused
                            && t.triggers.iter().any(|t| {
                                t.kind == wire::TaskTriggerKind::GitPush || t.next.is_some_and(|n| n != 0.0)
                            })
                    })
                })
        })
}

// ------------------------------------------------------------------------------------ the Inbox's (inbox.rs)

/// The run rid, going here with token: its Bot's chat, its task and its name.
pub(crate) fn run_held(server: &Server, rid: &str, token: Option<&str>) -> Option<(String, String, String)> {
    let h = server.tasks.running.get(rid)?;
    let given = token.unwrap_or_default();
    // (compared in constant time)
    let (a, b) = (given.as_bytes(), h.token.as_bytes());
    let differ = a.len() != b.len() || a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) != 0;
    (!differ).then(|| (h.sid.clone(), h.task.clone(), h.name.clone()))
}

/// Is the run being stopped (its Inbox waits end)?
pub(crate) fn run_stopping(server: &Server, rid: &str) -> bool {
    server
        .tasks
        .running
        .get(rid)
        .is_none_or(|h| h.stop.is_some())
}

/// An Inbox ask's request (inbox_raise, inbox_revise) of the run rid with its secrets masked in all it shows: its
/// body, title, buttons, form and its pictures' names (Store.mask_ask).
pub(crate) fn mask_ask(server: &Server, sid: &str, rid: &str, msg: &Value) -> Value {
    let Some(st) = server
        .tasks
        .stores
        .get(sid)
        .filter(|st| st.secrets.get(rid).is_some_and(|s| !s.is_empty()))
    else {
        return msg.clone();
    };
    let named = |name: &Value| match name.as_str() {
        Some(n) => json!(st.mask_str(rid, n).replace(MASK, "secret")),
        None => name.clone(),
    };
    let mut out = msg.clone();
    for k in ["body", "title"] {
        if !msg[k].is_null() {
            out[k] = st.mask(rid, &msg[k]);
        }
    }
    if let Some(body) = msg["body"].as_str() {
        let mut body = body.to_owned();
        for p in msg["pictures"].as_array().into_iter().flatten() {
            if let Some(name) = p["name"].as_str()
                && named(&p["name"]) != json!(name)
            {
                body = body.replace(
                    &format!("]({name})"),
                    &format!("]({})", py_str(&named(&p["name"]))),
                );
            }
        }
        out["body"] = json!(st.mask_str(rid, &body));
    }
    if let Some(buttons) = msg["buttons"].as_array() {
        out["buttons"] = json!(
            buttons
                .iter()
                .map(|b| {
                    if !b.is_object() {
                        return st.mask(rid, b);
                    }
                    let mut b = b.clone();
                    if b.get("label").is_some() {
                        b["label"] = st.mask(rid, &b["label"]);
                    }
                    if b.get("picture").is_some() {
                        b["picture"] = named(&b["picture"]);
                    }
                    b
                })
                .collect::<Vec<_>>()
        );
    }
    if let Some(form) = msg["form"].as_array() {
        let masked: Vec<Value> = form
            .iter()
            .map(|f| {
                if let Ok(typed) = serde_json::from_value::<wire::TaskField>(f.clone()) {
                    json!(st.mask_form(rid, &[typed])[0])
                } else {
                    match f.as_object() {
                        Some(map) => Value::Object(
                            map.iter()
                                .map(|(k, v)| {
                                    let v = if matches!(k.as_str(), "label" | "default" | "choices") {
                                        st.mask(rid, v)
                                    } else {
                                        v.clone()
                                    };
                                    (k.clone(), v)
                                })
                                .collect(),
                        ),
                        None => f.clone(),
                    }
                }
            })
            .collect();
        out["form"] = json!(masked);
    }
    if let Some(pictures) = msg["pictures"].as_array() {
        out["pictures"] = json!(
            pictures
                .iter()
                .map(|p| {
                    let mut p = p.clone();
                    if p.is_object() {
                        p["name"] = named(&p["name"]);
                    }
                    p
                })
                .collect::<Vec<_>>()
        );
    }
    out
}

/// A line in the run rid's log, if it's one of the Bot sid's runs.
pub(crate) fn run_log(
    server: &Server,
    sid: &str,
    rid: &str,
    kind: &str,
    text: &str,
    values: Value,
) {
    if let Some(st) = server.tasks.stores.get(sid)
        && st.runs.contains_key(rid)
    {
        st.log(rid, kind, text, &[("values", values)]);
    }
}

/// A run waiting for input as one of its Inbox asks waits (on), or not any more.
pub(crate) fn run_waiting(server: &mut Server, rid: &str, on: bool) {
    waiting(server, rid, on);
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
        .and_then(|s| s.meta.bot_name().filter(|n| !n.is_empty()).map(str::to_owned))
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
            wire::ErrorCode::AccessDenied,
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
        .map_or(Value::Null, |s| json!(s.meta.started_by)))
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
            Ok(()) => encode(wire::TaskReported {
                req: req_of(msg),
                ..Default::default()
            }),
            Err(e) => error(msg, e),
        });
    }
    let host = host_of(server)?;
    let msg = msg.clone();
    tokio::spawn(async move {
        let answer = match script_ask(&host, &msg).await {
            Ok((said, values)) => encode(wire::TaskAnswer {
                req: req_of(&msg),
                text: said,
                values: Some(
                    values
                        .as_object()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
                ),
                ..Default::default()
            }),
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
        if st.keep_secret(&rid, secret)? {
            crate::inbox::masked(server, &sid, &rid);
        } else {
            st.log(
                &rid,
                "warning",
                &say_with("tasks.secret_short", &[("n", SECRET_MIN.into())]),
                &[],
            );
        }
    }
    let Some(st) = server.tasks.stores.get_mut(&sid) else {
        return Err(copy("host_errors.no_run"));
    };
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
            &say_with("tasks.pictures_not_kept", &[("why", why.into())]),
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
        let task = st.find(&held_task).map(|i| st.tasks[i].clone()).unwrap_or_else(|| KeptTask {
            name: if held_name.is_empty() { "Task".to_owned() } else { held_name },
            notify_failure: false,
            ..Default::default()
        });
        if truthy(&msg["error"]) {
            if !task.notify_failure {
                return Err(copy("host_errors.task_no_fallback"));
            }
            st.update(&rid, |r| r.handed = true);
        }
        let tool = server.sessions.get(&sid).is_some_and(|s| {
            matches!(
                sessions::program(s.meta.model.as_deref()),
                "claude" | "pi" | "codex"
            )
        });
        (sid, form, text, task.name.clone(), tool)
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
    form: Vec<wire::TaskField>,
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
        && st.runs.get(rid).is_some_and(KeptRun::going)
    {
        st.update(rid, |r| {
            r.status = if on { wire::TaskRunStatus::Asking } else { wire::TaskRunStatus::Running };
        });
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
    form: Vec<wire::TaskField>,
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
            st.update(rid, |r| r.asks = Some(r.asks.unwrap_or(0) + 1));
        }
        let run = st.runs.get(rid).cloned().unwrap_or_else(|| KeptRun { id: rid.to_owned(), ..Default::default() });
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
        said = say_with("tasks.answer_reminder", &[("run", rid.into())]);
        w.said = new_id();
    }
    let mut server = host.lock().unwrap();
    let mut w = server.tasks.waits.remove(&key).unwrap();
    if tool && !w.answered && !w.failed {
        w.text = Some(match &w.refused {
            Some(wrong) => say_with("tasks.answer_refused", &[("wrong", wrong.into())]),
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
        if s.deleting.is_some() || s.meta.archived {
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
            server.sessions.insert(sid.to_owned(), s);
            let sent = sessions::take_input(&mut server, sid, value, sender);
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
fn answer(server: &mut Server, s: &Session, msg: &Value, req: Req) -> Result<Value, String> {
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
        return Err(say_with(
            "host_errors.task_not_asking",
            &[("run", (py_str(rid)).into())],
        ));
    };
    let w = server.tasks.waits.get_mut(&key).unwrap();
    let (mut values_map, mut said) = (None, String::new());
    if !w.form.is_empty() {
        let got = answered(&msg["answer"], &w.form);
        if let Err(wrong) = &got {
            let wrong = wrong.clone();
            w.refused = Some(wrong.clone());
            return Err(format!(
                "{}\n\n{}",
                not_as_asked(&wrong),
                form_said(&w.form, true)
            ));
        }
        values_map = got.ok();
    } else {
        said = msg["text"].as_str().unwrap_or_default().to_owned();
        if said.trim().is_empty() {
            w.refused = Some(copy("tasks.answer_no_text"));
            return Err(not_as_asked(&copy("tasks.answer_no_text")));
        }
    }
    w.answered = true;
    w.values = values_map
        .as_ref()
        .map_or(Value::Null, |m| {
            Value::Object(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        });
    w.text = Some(said.clone());
    w.done = true;
    let name = w.name.clone();
    if let Some(list) = server.tasks.waiting.get_mut(sid) {
        list.retain(|k| *k != key);
    }
    publish(&server.tasks);
    Ok(encode(wire::TaskAnswered {
        req,
        session: sid.to_owned(),
        run: rid.as_str().unwrap_or_default().to_owned(),
        task: name,
        text: values_map.is_none().then_some(said),
        values: values_map,
        ..Default::default()
    }))
}

/// Is a run of a task going for the chat sid (its Bot's, or one it ran)?
pub(crate) fn running_for(server: &Server, sid: &str) -> bool {
    server.tasks.running.values().any(|r| r.sid == sid)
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
/// A run going here with its token, as a chat it starts takes it: its Bot's chat, its task, its name, who ran it.
pub(crate) struct Came {
    pub sid: String,
    pub task: String,
    pub run: String,
    pub name: String,
    /// Who ran it ({id, verified}: a mesh member's), as its Held keeps it.
    pub by: Value,
}

pub(crate) fn run_came(server: &Server, rid: &str, token: &str) -> Option<Came> {
    let (sid, task, name) = run_held(server, rid, Some(token))?;
    let by = server.tasks.running.get(rid)?.by.clone();
    Some(Came { sid, task, run: rid.to_owned(), name, by })
}

/// chat, started by the run rid of the Bot sid: kept in its record (chats).
pub(crate) fn add_chat(server: &mut Server, rid: &str, sid: &str, chat: &str) {
    let Some(st) = server.tasks.stores.get_mut(sid) else {
        return;
    };
    if !st.runs.contains_key(rid) {
        return;
    }
    st.update(rid, |r| {
        r.chats.push(chat.to_owned());
        let over = r.chats.len().saturating_sub(CHATS_KEPT);
        r.chats.drain(..over);
    });
}

/// s, a chat a task's run started, at a turn's end: its Bot told, as a message from it.
pub(crate) fn chat_over(server: &mut Server, s: &mut Session, result: &Value, over: &str) {
    let Some(came) = s.meta.task_run.clone().filter(|c| !c.ended && !c.told) else {
        return;
    };
    let bot = came.run.bot.clone();
    if bot.is_empty() {
        return;
    }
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
    let rid = came.run.run.clone();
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
    if let Some(run) = s.meta.task_run.as_mut() {
        run.pending.push(crate::meta::TaskRunSaid { id: new_id(), text, over: over.to_owned() });
        run.ended |= over == "finished";
    }
    let _ = s.save(dir);
    telling(server, s.session_id());
}

/// What chats a task's run started had still to tell their Bots as the host last stopped: told now.
fn resume_told(server: &mut Server) {
    let cids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| s.meta.task_run.as_ref().is_some_and(|t| !t.pending.is_empty()))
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
            c.meta.task_run.as_ref().is_some_and(|t| !t.pending.is_empty())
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
        Option<String>,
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
            let Some(came) = c.meta.task_run.clone() else {
                return;
            };
            let Some(report) = came.pending.first().cloned() else {
                return;
            };
            let bot = came.run.bot.clone();
            if server
                .sessions
                .get(&bot)
                .is_none_or(|b| b.deleting.is_some())
            {
                let c = server.sessions.get_mut(cid).unwrap();
                if let Some(run) = c.meta.task_run.as_mut() {
                    run.pending.clear();
                }
                let _ = c.save(&dir);
                return;
            }
            if at.as_deref() != Some(report.id.as_str()) {
                at = Some(report.id.clone());
                begun = Instant::now();
                retry = None;
            }
            let free =
                retry.is_none_or(|r| Instant::now() >= r) && server.tasks.turns.insert(bot.clone());
            if free {
                let b = &server.sessions[&bot];
                let mut gave = false;
                if b.deleting.is_none() && !b.busy && !b.meta.archived {
                    let c = &server.sessions[cid];
                    let sender = json!({"kind": "subagent", "name": c.title().unwrap_or_default(),
                        "host": server.id(), "host_name": server.name(), "session": cid, "bot": bot,
                        "task": came.run.task, "task_name": came.run.name.clone().unwrap_or_default(),
                        "run": came.run.run, "over": if report.over.is_empty() { "finished" } else { report.over.as_str() }});
                    let value = json!({"type": "user", "uuid": report.id, "message": {"role": "user", "content": report.text}});
                    let sent = sessions::take_input(&mut server, &bot, value, sender.clone());
                    match sent {
                        Err(e) => {
                            eprintln!("baude-server: telling {bot} what {cid} said: {e}");
                            let key = ("error".to_owned(), at.clone().unwrap_or_default());
                            if said.insert(key) {
                                let note = say_with(
                                    "tasks.agent_not_told",
                                    &[
                                        ("bot", (bot_name(&server, &bot)).into()),
                                        ("name", sender["name"].clone().into()),
                                        ("error", e.into()),
                                    ],
                                );
                                said_on_run(&mut server, &bot, &came.run.run, &note);
                            }
                            retry = Some(Instant::now() + Duration::from_secs_f64(RETELL_S));
                        }
                        Ok(()) => {
                            let c = server.sessions.get_mut(cid).unwrap();
                            if let Some(run) = c.meta.task_run.as_mut() {
                                run.pending.retain(|r| Some(&r.id) != at.as_ref());
                            }
                            let _ = c.save(&dir);
                            gave = true;
                        }
                    }
                } else if begun.elapsed().as_secs_f64() > BUSY_SAID_S
                    && said.insert(("busy".to_owned(), at.clone().unwrap_or_default()))
                {
                    let title = server.sessions[cid].title().unwrap_or_default();
                    let name = bot_name(&server, &bot);
                    let note = say_with(
                        "tasks.agent_waiting",
                        &[("bot", name.into()), ("name", title.into())],
                    );
                    said_on_run(&mut server, &bot, &came.run.run, &note);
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

fn said_on_run(server: &mut Server, bot: &str, rid: &str, note: &str) {
    if let Some(st) = store_of(server, bot) {
        if st.runs.contains_key(rid) {
            st.log(rid, "status", note, &[]);
        }
    }
}

fn bot_name(server: &Server, bot: &str) -> String {
    server
        .sessions
        .get(bot)
        .and_then(|b| b.meta.bot_name().filter(|n| !n.is_empty()).map(str::to_owned))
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
            s.meta.bot.is_some() && !s.meta.archived && s.deleting.is_none()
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
        for task in st.tasks.iter_mut().filter(|t| !t.paused) {
            let tid = task.id.clone();
            for t in &mut task.triggers {
                if t.kind == wire::TaskTriggerKind::Schedule && let Some(next) = t.next {
                    if next <= at {
                        let payload = json!({"time": iso_minutes(at)});
                        t.fired = Some(at);
                        t.next = Some(next_run(t, at));
                        changed_any = true;
                        fire.push((tid.clone(), t.clone(), payload));
                    }
                } else if t.kind == wire::TaskTriggerKind::GitPush {
                    let trid = t.id.clone();
                    let poll = t.poll_s.unwrap_or(POLL_S) as f64;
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
            let task = server.tasks.stores[&sid].find(&tid).map(|i| server.tasks.stores[&sid].tasks[i].clone());
            let result = task.map(|task| {
                begin(
                    server,
                    &mut s,
                    &task,
                    Some(&trigger),
                    wire::TaskRunKind::Schedule,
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
            if let Some(i) = st.find(&tid)
                && let Some(t) = st.tasks[i].triggers.iter_mut().find(|t| t.id == trigger.id)
            {
                t.error = match result {
                    Some(Err(e)) => Some(e),
                    _ => None,
                };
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
async fn look(host: Host, looks: Vec<(String, String, String, KeptTrigger)>) {
    for (sid, tid, trid, t) in looks {
        let t2 = t.clone();
        let got = tokio::task::spawn_blocking(move || pushed(&t2))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let (head, payload, err) = match got {
            Ok((head, payload)) => (Some(head), payload, None),
            Err(e) => (t.seen.clone(), None, Some(cut(&e, 300))),
        };
        let mut server = host.lock().unwrap();
        if server.stopped || !server.sessions.contains_key(&sid) {
            continue;
        }
        let Some(st) = store_of(&mut server, &sid) else {
            continue;
        };
        let Some(i) = st.find(&tid) else {
            continue;
        };
        let task = st.tasks[i].clone();
        let Some(trig) = task.triggers.iter().find(|x| x.id == trid) else {
            continue;
        };
        if trig.seen != t.seen {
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
        if trig.seen != head || trig.error != err {
            let mut trig = trig.clone();
            trig.seen = head;
            trig.error = err;
            let mut result = Ok(());
            if let Some(payload) = payload {
                trig.fired = Some(now());
                let mut s = server.sessions.remove(&sid).unwrap();
                result = begin(
                    &mut server,
                    &mut s,
                    &task,
                    Some(&trig),
                    wire::TaskRunKind::GitPush,
                    payload,
                    &json!({}),
                    Value::Null,
                    false,
                    None,
                    Vec::new(),
                )
                .map(drop);
                server.sessions.insert(sid.clone(), s);
            }
            if let Err(e) = result {
                trig.error = Some(e);
            }
            let st = server.tasks.stores.get_mut(&sid).unwrap();
            if let Some(i) = st.find(&tid)
                && let Some(slot) = st.tasks[i].triggers.iter_mut().find(|x| x.id == trid)
            {
                *slot = trig;
            }
            st.save();
            server.dirty = true;
        }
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
    let req = req_of(msg);
    let path_str = path.as_str().map(str::to_owned);
    if !named {
        return encode(wire::File {
            req,
            path: path_str,
            error: Some("not a background task's output in that session".into()),
            ..Default::default()
        });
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
        Ok((size, data)) => encode(wire::File {
            req,
            path: path_str,
            size: Some((size as i64).into()),
            truncated: Some(size > n),
            data: Some(STANDARD.encode(&data)),
            ..Default::default()
        }),
        Err(e) => {
            let text = os_text(&e, None);
            let strerror = text
                .split_once("] ")
                .map_or(text.as_str(), |(_, s)| s)
                .to_owned();
            encode(wire::File {
                req,
                path: path_str,
                error: Some(strerror),
                ..Default::default()
            })
        }
    }
}

#[cfg(test)]
mod kept_tests {
    use super::*;

    fn said(value: &Value) -> Value {
        match value {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| (k.clone(), said(v)))
                    .filter(|(_, v)| {
                        !matches!(v, Value::Null | Value::Bool(false))
                            && v.as_object().is_none_or(|o| !o.is_empty())
                            && v.as_array().is_none_or(|a| !a.is_empty())
                    })
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(said).collect()),
            Value::Number(n) => json!(n.as_f64()),
            other => other.clone(),
        }
    }

    /// Every Bot's kept tasks and runs on this machine load, and saved again say all they said (and as the wire
    /// shows them, they're Tasks and TaskRuns).
    #[test]
    fn kept_tasks_and_runs_load_and_save_all_they_say() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let bots = std::env::var_os("BAUDE_TEST_BOTS")
            .map_or_else(|| Path::new(&home).join(".local/share/baude/server/bots"), PathBuf::from);
        for bot in fs::read_dir(bots).into_iter().flatten().flatten() {
            let folder = bot.path().join("tasks");
            if let Ok(text) = fs::read(folder.join("tasks.json")) {
                let kept: Value = serde_json::from_slice(&text).unwrap();
                for was in kept["tasks"].as_array().into_iter().flatten() {
                    let mut was = was.clone();
                    was.as_object_mut().unwrap().shift_remove("fallback");
                    let task: KeptTask = serde_json::from_value(was.clone()).unwrap_or_else(|e| panic!("{was}: {e}"));
                    assert_eq!(said(&json!(task)), said(&was));
                }
            }
            for run in fs::read_dir(folder.join("runs")).into_iter().flatten().flatten() {
                if run.path().extension().is_none_or(|e| e != "json") {
                    continue;
                }
                let was: Value = serde_json::from_slice(&fs::read(run.path()).unwrap()).unwrap();
                let mut was_kept = was.clone();
                was_kept.as_object_mut().unwrap().shift_remove("dry");
                let kept: KeptRun = serde_json::from_value(was).unwrap_or_else(|e| panic!("{}: {e}", run.path().display()));
                assert_eq!(said(&json!(kept)), said(&was_kept), "{}", run.path().display());
                serde_json::from_value::<wire::TaskRun>(json!(kept)).unwrap();
            }
        }
    }
}
