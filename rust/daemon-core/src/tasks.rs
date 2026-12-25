//! A Bot's tasks (docs/tasks-design.md): scripts its host keeps and runs, by hand or as one of
//! their triggers fires (a schedule; a git push to a branch of a repo on the host, seen by polling its head), each run
//! given its form filled, its Bot asked over the wire when the script can't decide or fails (task_ask), and kept
//! with its log. Scripts are Python (sdk/python/baudetask.py): the daemon starts them.
//!
//! Kept in the Bot's folder (bot_dir), tasks/: tasks.json, scripts/<version>.<ext>, runs/<id>.json and runs/<id>.log
//! (JSON lines), the latest RUNS_KEPT of them.
//!
//! Concurrency: a run is a tokio task; its script's output read by two more. What waits
//! (an ask of a Bot, its turn, a chat's reports) are tasks looking at the state under the one lock every 0.25
//! s.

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
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    time::sleep,
};

use crate::filelines::FileLines;
use crate::forms::{self, answered, clean_field, coerce, field_said};
use crate::imagehead;

use crate::{
    given::{self, Scalar},
    server::{Host, Server},
    sessions,
    state::{Session, bot_dir, expand, from_json, new_id, now, number, os_text, write_json_indented},
    taskvars,
    wording::{say, say_with},
};

use wire::TaskLogLineKind as LogKind;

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
const WATCHED: [LogKind; 3] = [LogKind::Out, LogKind::Err, LogKind::Say];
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

// ---------------------------------------------------------------------------------------------------- small conversions

/// An agent's result (any JSON its agent said), for other modules.
pub(crate) fn text_of(value: &Value) -> String {
    given::py_str(value)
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

/// The id a head gave, if it's one the host takes (and not the inline task's), else a new one.
fn short_id(given: Option<&str>) -> String {
    match given.filter(|g| crate::state::is_id(g)) {
        Some(given) if given != INLINE => given.to_owned(),
        _ => uuid::Uuid::new_v4().simple().to_string()[..12].to_owned(),
    }
}

pub(crate) fn version_of(script: &str) -> String {
    hex::encode(digest::digest(&digest::SHA256, script.as_bytes()).as_ref())[..12].to_owned()
}


// ------------------------------------------------------------------------------------------------- time of day

/// The host's clock, as its times of day are: its zone's name and how far ahead of UTC it is now (seconds).
pub(crate) fn clock() -> wire::Clock {
    let (zone, offset) = local(now() as i64);
    wire::Clock { zone: Some(Some(zone)), offset: Some(offset.into()) }
}

/// (the zone's name, its offset in seconds) at t.
fn local(t: i64) -> (String, i64) {
    crate::platform::local_zone_and_offset(t)
}

/// When a schedule t fires next after after: every's from after; at's the next time of day it's on (local).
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

/// A trigger as a head gives it (each field read as a number or text, whichever way it's sent).
#[derive(Default, Deserialize)]
#[serde(default)]
struct GivenTrigger {
    #[serde(deserialize_with = "given::string")]
    kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    id: Option<String>,
    every: Option<Scalar>,
    at: Option<Scalar>,
    days: Option<Days>,
    repo: Option<Scalar>,
    branch: Option<Scalar>,
    poll_s: Option<Scalar>,
    /// {field: the event's field it's filled from}: those that are texts.
    #[serde(deserialize_with = "texts")]
    fills: BTreeMap<String, String>,
}

/// A schedule's days as given: a list of them, or something that isn't one.
#[derive(Deserialize)]
#[serde(untagged)]
enum Days {
    List(Vec<Scalar>),
    Not(serde::de::IgnoredAny),
}

/// A trigger in a task's triggers as given: one, or something that isn't one.
#[derive(Deserialize)]
#[serde(untagged)]
enum TriggerGiven {
    Trigger(GivenTrigger),
    Not(serde::de::IgnoredAny),
}

/// An object's fields that are texts, not empty (anything else: none).
fn texts<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Object(m) => m
            .into_iter()
            .filter_map(|(k, v)| match v {
                Value::String(s) if !s.is_empty() => Some((k, s)),
                _ => None,
            })
            .collect(),
        _ => BTreeMap::new(),
    })
}

/// A trigger as it's given made one to keep (old: the same one as it was), or its error.
fn clean_trigger(t: &TriggerGiven, old: Option<&KeptTrigger>, fields: &[&str]) -> Result<KeptTrigger, String> {
    let wrong = || "a trigger is a schedule or a git push".to_owned();
    let TriggerGiven::Trigger(given) = t else {
        return Err(wrong());
    };
    let kind = match given.kind.as_deref() {
        Some("schedule") => wire::TaskTriggerKind::Schedule,
        Some("git_push") => wire::TaskTriggerKind::GitPush,
        _ => return Err(wrong()),
    };
    let old = old.filter(|o| o.kind == kind);
    let mut out = KeptTrigger {
        id: old.map(|o| o.id.clone()).filter(|i| !i.is_empty()).unwrap_or_else(|| short_id(given.id.as_deref())),
        kind,
        ..Default::default()
    };
    if kind == wire::TaskTriggerKind::Schedule {
        if let Some(every) = given.every.as_ref().filter(|e| **e != Scalar::Text(String::new())) {
            let every = every.py_int()?;
            if !(MIN_EVERY..=MAX_EVERY).contains(&every) {
                return Err(format!(
                    "every is in minutes, {MIN_EVERY} at least and a month at most"
                ));
            }
            out.every = Some(every);
        } else if let Some(at) = given.at.as_ref().filter(|a| a.truthy()).map(Scalar::py_str) {
            if !valid_at(&at) {
                return Err("at is a time of day, HH:MM".to_owned());
            }
            let days: Vec<i64> = match &given.days {
                None => (0..7).collect(),
                Some(Days::List(days)) => days.iter().map(Scalar::py_int).collect::<Result<_, _>>()?,
                Some(Days::Not(_)) => Vec::new(),
            };
            let days: BTreeSet<i64> = days.into_iter().filter(|d| (0..7).contains(d)).collect();
            if days.is_empty() {
                return Err("at needs a day to be on".to_owned());
            }
            let (h, m) = at.split_once(':').unwrap();
            out.at = Some(format!("{:02}:{m}", h.parse::<i64>().unwrap_or(0)));
            out.days = Some(days.into_iter().collect());
        } else {
            return Err(
                "a schedule runs every so many minutes (every), or at a time of day (at)"
                    .to_owned(),
            );
        }
        let same = old.is_some_and(|o| o.every == out.every && o.at == out.at && o.days == out.days);
        out.next = match old.and_then(|o| o.next) {
            Some(next) if same && next != 0.0 => Some(next),
            _ => Some(next_run(&out, now())),
        };
    } else {
        let repo = match &given.repo {
            Some(Scalar::Text(s)) => s.clone(),
            Some(r) if r.truthy() => r.py_str(),
            _ => String::new(),
        };
        let repo = expand(repo.trim())
            .to_string_lossy()
            .into_owned();
        if repo.is_empty() || !repo.starts_with('/') {
            return Err("a git push trigger needs a repo: a folder on the host".to_owned());
        }
        let branch = given
            .branch
            .as_ref()
            .filter(|b| b.truthy())
            .map_or_else(|| "main".to_owned(), |b| b.py_str().trim().to_owned());
        if !valid_branch(&branch) {
            return Err("not a branch's name".to_owned());
        }
        let poll = match given.poll_s.as_ref().filter(|p| p.truthy()) {
            Some(p) => p.py_int()?,
            None => POLL_S,
        };
        out.poll_s = Some(poll.clamp(POLL_MIN, POLL_MAX));
        if let Some(o) = old
            && o.repo.as_deref() == Some(repo.as_str())
            && o.branch.as_deref() == Some(branch.as_str())
            && o.seen.as_deref().is_some_and(|s| !s.is_empty())
        {
            out.seen = o.seen.clone();
        }
        out.repo = Some(repo);
        out.branch = Some(branch);
    }
    let fills: BTreeMap<String, String> = given
        .fills
        .clone()
        .into_iter()
        .filter(|(k, _)| fields.contains(&k.as_str()))
        .map(|(k, v)| (k, cut(&v, 80)))
        .collect();
    out.fills = (!fills.is_empty()).then_some(fills);
    out.fired = old.and_then(|o| o.fired).filter(|f| *f != 0.0);
    Ok(out)
}

/// stop_on as a head gives it: a text, a list of them, or something that isn't either.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum StopOnGiven {
    One(String),
    Many(Vec<Scalar>),
    Not(serde::de::IgnoredAny),
}

/// stop_on as given as it's kept, or its error.
fn clean_stop_on(given: Option<&StopOnGiven>) -> Result<Vec<String>, String> {
    let list: Vec<Option<&str>> = match given {
        None => return Ok(Vec::new()),
        Some(StopOnGiven::One(s)) => vec![Some(s.as_str())],
        Some(StopOnGiven::Many(items)) => items
            .iter()
            .map(|i| match i {
                Scalar::Text(s) => Some(s.as_str()),
                _ => None,
            })
            .collect(),
        Some(StopOnGiven::Not(_)) => vec![None],
    };
    stop_on_list(list)
}

/// A run_task's stop_on, as it's kept, or its error.
fn clean_run_stop_on(given: Option<&wire::RunTaskStopOn>) -> Result<Vec<String>, String> {
    match given {
        None => Ok(Vec::new()),
        Some(wire::RunTaskStopOn::String(s)) => stop_on_list(vec![Some(s.as_str())]),
        Some(wire::RunTaskStopOn::Array(items)) => stop_on_list(items.iter().map(|s| Some(s.as_str())).collect()),
    }
}

/// stop_on's texts as they're kept (each once), or its error: a text that isn't one, an empty or long one, too many.
fn stop_on_list(list: Vec<Option<&str>>) -> Result<Vec<String>, String> {
    let ok = list.len() <= STOP_ON_MAX
        && list
            .iter()
            .all(|p| p.is_some_and(|p| !p.is_empty() && p.chars().count() <= STOP_ON_LEN));
    if !ok {
        return Err(say_with(
            "host_errors.stop_on_list",
            &[("n", STOP_ON_MAX.into()), ("chars", STOP_ON_LEN.into())],
        ));
    }
    let mut out: Vec<String> = Vec::new();
    for p in list.into_iter().flatten() {
        if !out.iter().any(|o| o == p) {
            out.push(p.to_owned());
        }
    }
    Ok(out)
}

/// A task as a head gives it (its set; each field read as the host always took it).
#[derive(Default, Deserialize)]
#[serde(default)]
struct GivenTask {
    #[serde(deserialize_with = "given::string")]
    id: Option<String>,
    name: Option<Scalar>,
    #[serde(deserialize_with = "given::text")]
    runtime: Option<String>,
    /// Its script: a text, or something said not to be one (absent or null: none given).
    script: Option<Scalar>,
    #[serde(deserialize_with = "given::every")]
    form: Vec<forms::GivenField>,
    #[serde(deserialize_with = "triggers_given")]
    triggers: Vec<TriggerGiven>,
    /// Its variables; none given (null): those it had.
    #[serde(deserialize_with = "variables_given")]
    variables: Option<Vec<taskvars::VariableGiven>>,
    /// Its bindings, {name: binding}; none given (null): those it had.
    #[serde(deserialize_with = "bindings_given")]
    bindings: Option<BTreeMap<String, taskvars::GivenBinding>>,
    #[serde(deserialize_with = "flag_given")]
    notify_failure: Option<bool>,
    /// (an older head's name for notify_failure)
    #[serde(deserialize_with = "flag_given")]
    fallback: Option<bool>,
    #[serde(deserialize_with = "flag_given")]
    notify_exit: Option<bool>,
    #[serde(deserialize_with = "given::py_int_truthy")]
    timeout_s: Option<i64>,
    /// stop_on, if it's given at all (null: none).
    #[serde(deserialize_with = "given::present")]
    stop_on: Option<Option<StopOnGiven>>,
    #[serde(deserialize_with = "given::truthy")]
    paused: bool,
}

/// A task's triggers as given (anything but a list: none).
fn triggers_given<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<TriggerGiven>, D::Error> {
    Ok(match Option::<Listed<TriggerGiven>>::deserialize(d)? {
        Some(Listed::List(items)) => items,
        _ => Vec::new(),
    })
}

/// A task's variables as given (null: none given; anything else not a list: an empty one).
fn variables_given<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<taskvars::VariableGiven>>, D::Error> {
    Ok(match Option::<Listed<taskvars::VariableGiven>>::deserialize(d)? {
        None => None,
        Some(Listed::List(items)) => Some(items),
        Some(Listed::Not(_)) => Some(Vec::new()),
    })
}

/// A task's bindings as given (null: none given; anything else not an object: an empty one).
fn bindings_given<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<BTreeMap<String, taskvars::GivenBinding>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Bindings {
        Map(BTreeMap<String, taskvars::GivenBinding>),
        Not(serde::de::IgnoredAny),
    }
    Ok(match Option::<Bindings>::deserialize(d)? {
        None => None,
        Some(Bindings::Map(m)) => Some(m),
        Some(Bindings::Not(_)) => Some(BTreeMap::new()),
    })
}

/// A list given, or something that isn't one.
#[derive(Deserialize)]
#[serde(untagged)]
enum Listed<T> {
    List(Vec<T>),
    Not(serde::de::IgnoredAny),
}

/// A flag given (null too), by its truthiness; none if it isn't given at all.
fn flag_given<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(Some(Scalar::deserialize(d)?.truthy()))
}

/// (task as it's kept, its script if one was given) for a task as a head gives it (its set: any of its fields),
/// checked and cleaned against the one it replaces.
fn clean(task: GivenTask, old: Option<&KeptTask>) -> Result<(KeptTask, Option<String>), String> {
    let runtime = match task.runtime.as_deref() {
        Some(r) if RUNTIMES.contains(&r) => given::read_as(&Value::String(r.to_owned()))?,
        Some(_) => return Err("a task's runtime is python, shell or bot".to_owned()),
        None => old.map_or(wire::TaskRuntime::Python, |o| o.runtime),
    };
    let script = match &task.script {
        None => {
            if old.is_none() {
                return Err("a task needs a script".to_owned());
            }
            None
        }
        Some(Scalar::Text(s)) if !s.trim().is_empty() => {
            if s.len() > SCRIPT_MAX {
                return Err("its script is too long".to_owned());
            }
            Some(s.clone())
        }
        _ => return Err("a task needs a script".to_owned()),
    };
    let form = task
        .form
        .iter()
        .take(FIELDS_MAX)
        .map(clean_field)
        .collect::<Result<Vec<_>, _>>()?;
    let names: BTreeSet<&str> = form.iter().map(|f| f.name.as_str()).collect();
    if names.len() != form.len() {
        return Err("two form fields have one name".to_owned());
    }
    let names: Vec<&str> = names.into_iter().collect();
    let olds: &[KeptTrigger] = old.map_or(&[], |o| &o.triggers);
    let mut triggers = task
        .triggers
        .iter()
        .take(TRIGGERS_MAX)
        .map(|t| {
            let id = match t {
                TriggerGiven::Trigger(t) => t.id.as_deref(),
                TriggerGiven::Not(_) => None,
            };
            let old = olds.iter().find(|o| Some(o.id.as_str()) == id);
            clean_trigger(t, old, &names)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let variables = match &task.variables {
        None => old.map(|o| o.variables.clone()).unwrap_or_default(),
        Some(given) => taskvars::clean_variables(given)?,
    };
    let bindings = match &task.bindings {
        Some(given) => taskvars::clean_bindings(given, &variables),
        None => old
            .map(|o| o.bindings.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|(name, _)| variables.iter().any(|v| v.name == *name))
            .collect(),
    };
    let given_name = task
        .name
        .as_ref()
        .filter(|n| n.truthy())
        .map(|n| cut(&crate::text::words(&n.py_str()).join(" "), 80))
        .unwrap_or_default();
    let name = if !given_name.is_empty() {
        given_name
    } else if let Some(script) = &script {
        cut(script.trim().lines().next().unwrap_or_default(), 40)
    } else {
        old.map(|o| o.name.clone()).unwrap_or_default()
    };
    let name = if name.is_empty() { "Task".to_owned() } else { name };
    let id = old
        .map(|o| o.id.clone())
        .filter(|i| !i.is_empty())
        .unwrap_or_else(|| short_id(task.id.as_deref()));
    let version = match &script {
        Some(s) => version_of(s),
        None => old.map(|o| o.version.clone()).unwrap_or_default(),
    };
    let notify_failure = task
        .notify_failure
        .or(task.fallback)
        .unwrap_or_else(|| old.is_none_or(|o| o.notify_failure));
    let notify_exit = task.notify_exit.unwrap_or_else(|| old.is_some_and(|o| o.notify_exit));
    let timeout = task
        .timeout_s
        .or(old.and_then(|o| o.timeout_s).filter(|t| *t != 0))
        .unwrap_or(TIMEOUT_S);
    let stop_on = match &task.stop_on {
        Some(v) => clean_stop_on(v.as_ref())?,
        None => old.map(|o| o.stop_on.clone()).unwrap_or_default(),
    };
    if old.is_some_and(|o| o.paused) && !task.paused {
        let at = now();
        for t in &mut triggers {
            if t.kind == wire::TaskTriggerKind::Schedule {
                t.next = Some(next_run(t, at));
            }
        }
    }
    Ok((
        KeptTask {
            id,
            name,
            runtime,
            version,
            form,
            triggers,
            variables,
            bindings,
            notify_failure,
            notify_exit,
            timeout_s: Some(timeout.clamp(10, TIMEOUT_MAX)),
            stop_on,
            paused: task.paused,
        },
        script,
    ))
}

/// A line of a run's log: what it says, of what kind (its time put on as it's written).
fn log_line(kind: LogKind, text: &str) -> wire::TaskLogLine {
    wire::TaskLogLine { kind, text: text.to_owned(), ..Default::default() }
}

/// A form's values as a log line keeps them (the wire's: each any JSON, in the schema).
fn values_of(v: Option<&forms::Values>) -> Option<Option<BTreeMap<String, Value>>> {
    v.map(|v| Some(forms::wire_values(v)))
}

/// A form's values said as JSON.
fn values_said(v: Option<&forms::Values>) -> String {
    v.map_or_else(|| "null".to_owned(), |v| serde_json::to_string(v).unwrap_or_default())
}

/// A form with each of secrets masked in what it shows: its labels, defaults and choices.
fn mask_form(form: &[wire::TaskField], secrets: &[String]) -> Vec<wire::TaskField> {
    form.iter()
        .map(|f| wire::TaskField {
            label: f.label.clone().map(|l| l.map(|l| mask_text(&l, secrets))),
            default: f.default.as_ref().map(|d| masked(d, secrets)),
            choices: f.choices.clone().map(|c| c.map(|c| c.iter().map(|c| mask_text(c, secrets)).collect())),
            ..f.clone()
        })
        .collect()
}

/// A field's default (the schema's any JSON) with each of secrets in what it says masked, the longest first.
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
    let asked = GivenTask {
        runtime: r.runtime.map(|r| crate::state::tag(&r)),
        script: Some(Scalar::Text(script.to_owned())),
        timeout_s: r.timeout_s.as_ref().and_then(baude_wire::Integer::as_i64).filter(|t| *t != 0),
        stop_on: r.stop_on.as_ref().map(|s| {
            Some(match s {
                wire::RunTaskStopOn::String(s) => StopOnGiven::One(s.clone()),
                wire::RunTaskStopOn::Array(a) => StopOnGiven::Many(a.iter().cloned().map(Scalar::Text).collect()),
            })
        }),
        name: Some(Scalar::Text(name)),
        ..Default::default()
    };
    let (mut task, script) = clean(asked, None)?;
    task.id = INLINE.into();
    task.notify_failure = false;
    task.notify_exit = !waited;
    Ok((task, script))
}

/// A description as it's kept: its first line, trimmed, at most DESCRIPTION_MOST characters; None if it's empty.
fn one_line(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(match line.char_indices().nth(DESCRIPTION_MOST) {
        Some((at, _)) => format!("{}…", line[..at].trim_end()),
        None => line.to_owned(),
    })
}

const DESCRIPTION_MOST: usize = 160;

/// What a trigger's event says (a push's, a schedule's), each of its fields a text: a run's payload.
pub(crate) type Event = BTreeMap<String, String>;

/// A run's inputs as a head gives them: the schema's object of any JSON (coerce reads each as its field takes it).
type Given = BTreeMap<String, Value>;

/// An inline run's inputs: each named as a form field is, a text, number or true or false as given, else JSON.
fn loose(given: &Given) -> forms::Values {
    let mut out = forms::Values::new();
    for (k, v) in given.iter().take(FIELDS_MAX) {
        if is_field_name(k) {
            out.insert(
                k.clone(),
                match v {
                    Value::String(s) => forms::FieldValue::Text(s.clone()),
                    Value::Number(n) => forms::FieldValue::Number(n.clone()),
                    Value::Bool(b) => forms::FieldValue::Flag(*b),
                    other => forms::FieldValue::Text(cut(&other.to_string(), 20000)),
                },
            );
        }
    }
    out
}

/// (inputs, what's missing) for a run of task.
fn fill(
    task: &KeptTask,
    payload: &Event,
    fills: Option<&BTreeMap<String, String>>,
    given: &Given,
) -> Result<(forms::Values, Vec<String>), String> {
    let mut out = forms::Values::new();
    let text = |v: &String| Value::String(v.clone());
    let mut missing = Vec::new();
    for f in &task.form {
        let name = f.name.as_str();
        if let Some(v) = given.get(name) {
            out.insert(name.to_owned(), coerce(f, v)?);
        } else if let Some(v) = fills.and_then(|f| f.get(name)).and_then(|k| payload.get(k)) {
            out.insert(name.to_owned(), coerce(f, &text(v))?);
        } else if let Some(v) = payload.get(name) {
            out.insert(name.to_owned(), coerce(f, &text(v))?);
        } else if let Some(d) = f.default.as_ref().filter(|d| !d.is_null()) {
            out.insert(name.to_owned(), coerce(f, d)?);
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
                    forms::FieldValue::Flag(false)
                } else {
                    forms::FieldValue::Text(String::new())
                },
            );
        }
    }
    Ok((out, missing))
}

/// answered for a Bot with no answer_task tool: the JSON object in what it said.
fn in_reply(text: &str, form: &[wire::TaskField]) -> (Option<forms::Values>, Option<String>) {
    let (start, end) = (text.find('{'), text.rfind('}'));
    let got = match (start, end) {
        (Some(s), Some(e)) if s < e => serde_json::from_str::<Value>(&text[s..=e]).ok(),
        _ => None,
    };
    match got {
        Some(got) if got.is_object() => match answered(&got, form) {
            Ok(values) => (Some(values), None),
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

/// A routine as an older host kept it (a Bot's prompt on a schedule), each field read as it was written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Routine {
    #[serde(deserialize_with = "given::string")]
    id: Option<String>,
    #[serde(deserialize_with = "given::truthy_as")]
    name: Option<String>,
    #[serde(deserialize_with = "given::truthy_as")]
    every: Option<i64>,
    #[serde(deserialize_with = "given::truthy_as")]
    at: Option<String>,
    #[serde(deserialize_with = "given::truthy_as")]
    days: Option<Vec<i64>>,
    #[serde(deserialize_with = "given::given")]
    next: Option<f64>,
    #[serde(deserialize_with = "given::said_opt")]
    prompt: Option<String>,
    #[serde(deserialize_with = "given::truthy")]
    paused: bool,
}

/// (a task, its script) for a routine as it was kept (a Bot's prompt on a schedule).
fn from_routine(routine: &Routine) -> (KeptTask, String) {
    let routine = routine.clone();
    let id = match routine.id.as_deref().filter(|i| crate::state::is_id(i)) {
        Some(id) => id.to_owned(),
        None => {
            let said = serde_json::to_string(&routine).unwrap_or_default();
            hex::encode(digest::digest(&digest::SHA256, said.as_bytes()).as_ref())[..12].to_owned()
        }
    };
    let mut trigger = KeptTrigger {
        id: format!("{}-s", cut(&id, 10)),
        kind: wire::TaskTriggerKind::Schedule,
        next: routine.next,
        ..Default::default()
    };
    if routine.every.is_some() {
        trigger.every = routine.every;
    } else {
        trigger.at = Some(routine.at.unwrap_or_else(|| "09:00".into()));
        trigger.days = Some(routine.days.unwrap_or_else(|| (0..7).collect()));
    }
    if trigger.next.is_none() {
        trigger.next = Some(next_run(&trigger, now()));
    }
    let prompt = routine.prompt.clone().unwrap_or_default();
    (
        KeptTask {
            id,
            name: routine.name.unwrap_or_else(|| "Task".into()),
            runtime: wire::TaskRuntime::Bot,
            version: version_of(&prompt),
            triggers: vec![trigger],
            notify_failure: false,
            notify_exit: false,
            timeout_s: Some(TIMEOUT_S),
            paused: routine.paused,
            ..Default::default()
        },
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
fn pushed(t: &KeptTrigger) -> Result<(String, Option<Event>), String> {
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
    let payload: Event = [
        ("repo", repo),
        ("branch", branch),
        ("before", seen),
        ("after", head.as_str()),
        ("commit", head.as_str()),
        ("author", author),
        ("message", message),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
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
fn python_of(server: &mut Server) -> String {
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

/// text as a code block, whatever ```s are in it: a log's <module>, __init__ and #s are read as they are.
fn fenced(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}\n{fence}")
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
fn picture(p: &wire::InboxPictureData) -> Result<(wire::InboxPicture, Vec<u8>), String> {
    let Some(name) = Some(p.name.as_str()).filter(|n| picture_name_ok(n)) else {
        return Err(say_with("inbox.bad_name", &[("name", p.name.as_str().into())]));
    };
    let bad = || say_with("inbox.bad_picture", &[("name", name.into())]);
    let given = &p.data;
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
        wire::InboxPicture {
            name: name.to_owned(),
            mime: mime.to_owned(),
            size: (data.len() as i64).into(),
            width: Some(size.map(|s| (s.0 as i64).into())),
            height: Some(size.map(|s| (s.1 as i64).into())),
        },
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
    /// Its trigger's event (a push's, a schedule's).
    #[serde(default, deserialize_with = "given::lenient")]
    pub payload: Option<Event>,
    /// Its form as filled.
    #[serde(default, deserialize_with = "given::lenient")]
    pub inputs: Option<forms::Values>,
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
    /// One line: what an inline run's script does (BaudeInternal#654).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The chat that ran it by hand (its session id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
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
        /// tasks.json: each task read alone (one this version can't read is left out, not the rest with it).
        #[derive(Default, Deserialize)]
        struct Kept {
            #[serde(default, deserialize_with = "given::each")]
            tasks: Vec<KeptTask>,
        }
        let kept: Kept = fs::read(folder.join("tasks.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let tasks: Vec<KeptTask> = kept.tasks.into_iter().filter(|t| !t.id.is_empty()).collect();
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
        run.name = run.name.map(text);
        run.error = run.error.map(text);
        run.inputs = run.inputs.map(|v| {
            v.into_iter()
                .map(|(k, v)| {
                    let v = match v {
                        forms::FieldValue::Text(t) => forms::FieldValue::Text(text(t)),
                        other => other,
                    };
                    (k, v)
                })
                .collect()
        });
        run.payload = run.payload.map(|e| e.into_iter().map(|(k, v)| (k, text(v))).collect());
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

    /// A script's pictures (a list of them, any JSON) kept with its run: their listings, or why they can't be.
    fn keep_pictures(&self, rid: &str, given: &[wire::InboxPictureData]) -> Result<Vec<wire::InboxPicture>, String> {
        let folder = self.pictures_dir(rid);
        let mut have: BTreeSet<String> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let Some(given) = Some(given).filter(|g| have.len() + g.len() <= PICTURES_KEPT) else {
            return Err(say_with("tasks.pictures_max", &[("n", PICTURES_KEPT.into())]));
        };
        let mut out = Vec::new();
        for p in given {
            let (mut listed, data) = picture(p)?;
            let original = listed.name.clone();
            if !listed.mime.starts_with("image/") {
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
            listed.name = name;
            out.push(listed);
        }
        Ok(out)
    }

    fn pictures(&self, rid: &str) -> Vec<wire::InboxPictureData> {
        let listed: Vec<wire::InboxPicture> = self
            .read_log(rid, LOG_SHOWN)
            .into_iter()
            .flat_map(|x| x.pictures.unwrap_or_default())
            .collect();
        let listed = &listed[listed.len().saturating_sub(PICTURES_GIVEN)..];
        let mut out = Vec::new();
        let mut room = GIVEN_BYTES;
        for p in listed.iter().rev() {
            if p.size.as_i64().unwrap_or(0).max(0) as u64 > room {
                break;
            }
            let Ok(data) = fs::read(self.pictures_dir(rid).join(&p.name)) else {
                continue;
            };
            room = room.saturating_sub(data.len() as u64);
            out.push(wire::InboxPictureData {
                name: p.name.clone(),
                mime: Some(Some(p.mime.clone())),
                data: STANDARD.encode(&data),
            });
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

    fn keep_secret(&mut self, rid: &str, value: &str) -> Result<bool, String> {
        let Some(value) = Some(value).filter(|v| v.trim().chars().count() >= SECRET_MIN) else {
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
        mask_form(form, self.secrets.get(rid).map_or(&[][..], Vec::as_slice))
    }

    fn mask_str(&self, rid: &str, text: &str) -> String {
        mask_text(text, self.secrets.get(rid).map_or(&[][..], Vec::as_slice))
    }

    /// A line in the run rid's log, written as it's said now: its text (and its values) masked.
    fn log(&self, rid: &str, line: wire::TaskLogLine) {
        let path = self.folder.join("runs").join(format!("{rid}.log"));
        if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
            return;
        }
        let secrets = self.secrets.get(rid).map_or(&[][..], Vec::as_slice);
        let line = wire::TaskLogLine {
            at: number(round3(now())),
            text: cut(&self.mask_str(rid, &line.text), 20000),
            values: line.values.map(|v| {
                v.map(|v| v.into_iter().map(|(k, v)| (k, masked(&v, secrets))).collect())
            }),
            ..line
        };
        let _ = crate::platform::mkdir_mode(path.parent().unwrap(), true, 0o700);
        let mut opts = fs::OpenOptions::new();
        opts.append(true).create(true);
        crate::platform::open_mode(&mut opts, 0o666);
        if let Ok(mut f) = opts.open(&path) {
            let _ = f.write_all(format!("{}\n", serde_json::to_string(&line).unwrap_or_default()).as_bytes());
        }
    }

    /// The run rid's log's last limit lines (those that are its lines).
    fn read_log(&self, rid: &str, limit: usize) -> Vec<wire::TaskLogLine> {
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
    /// Who ran it (a mesh member), if one did.
    by: Option<crate::meta::StartedBy>,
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
    values: Option<forms::Values>,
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
        for r in &routines {
            let (task, prompt) = from_routine(r);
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
        clock: Some(clock()),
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

/// Does a chat's task request need a shell's worth of leave too: a task run, bound, or set is a script run on this host
/// with its Bot's authority, each triggered run after it too (P537).
pub(crate) fn needs_shell(request: &Request) -> bool {
    match request {
        Request::RunTask(_) | Request::TaskBind(_) => true,
        Request::Tasks(t) => t.set.is_some(),
        _ => false,
    }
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
pub(crate) fn session_op(server: &mut Server, conn: u64, request: &Request, s: &mut Session) -> baude_wire::Outgoing {
    let req = Some(request.req().cloned());
    let result = match request {
        Request::TaskBind(b) => bind(server, s, b, req.clone()),
        Request::TaskChoices(c) => choices(server, conn, s, c, req.clone()),
        Request::AnswerTask(a) => {
            if s.meta.bot.is_none() {
                Err(copy("host_errors.tasks_bot_only"))
            } else {
                answer(server, s, a, req.clone())
            }
        }
        _ => {
            let by = server
                .connections
                .get(&conn)
                .and_then(|c| c.origin.as_ref())
                .map(|o| crate::meta::StartedBy { id: o.member.clone(), verified: o.verified });
            task_op(server, s, request, by, req.clone())
        }
    };
    result.unwrap_or_else(|e| crate::server::failed(req, e).into())
}

/// A task as task and task_bind answer it: with its latest runs.
fn task_reply(server: &Server, sid: &str, task: &KeptTask, script: bool, req: Req) -> baude_wire::Outgoing {
    let st = &server.tasks.stores[sid];
    baude_wire::Outgoing::from(wire::TaskReply {
        req,
        session: sid.to_owned(),
        task: Some(shown(&server.tasks, st, task, script)),
        runs: Some(st.latest(Some(&task.id), RUNS_SHOWN).iter().map(KeptRun::shown).collect()),
        clock: Some(clock()),
        ..Default::default()
    })
}

use crate::server::Req;

/// tasks, task, run_task, task_run, task_stop for the Bot s.
fn task_op(
    server: &mut Server,
    s: &mut Session,
    request: &Request,
    by: Option<crate::meta::StartedBy>,
    req: Req,
) -> Result<baude_wire::Outgoing, String> {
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
                let given: GivenTask = given::read_as(&Value::Object(given.clone().into_iter().collect()))?;
                let st = server.tasks.stores.get_mut(&sid).unwrap();
                let old = given.id.as_deref().and_then(|id| st.find(id)).map(|i| st.tasks[i].clone());
                if old.is_none() && st.tasks.len() >= TASKS_MAX {
                    return Err(copy("host_errors.task_limit"));
                }
                let (task, script) = clean(given, old.as_ref())?;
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
            Ok(baude_wire::Outgoing::from(wire::TasksReply { req, ..listing(&server.tasks, st, &sid, saved) }))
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
                let stop_on = clean_run_stop_on(r.stop_on.as_ref())?;
                let st = &server.tasks.stores[&sid];
                let Some(i) = r.id.as_deref().and_then(|id| st.find(id)).filter(|_| !s.meta.archived) else {
                    return Err(copy("host_errors.no_task"));
                };
                (st.tasks[i].clone(), None, stop_on)
            };
            let inputs: Given = r.inputs.clone().unwrap_or_default();
            let run = begin(server, s, &task, None, wire::TaskRunKind::Manual, Event::new(), &inputs, by, waited, script, stop_on)?;
            // (what it does, in a line, and the chat it was asked for from: kept with its run)
            let description = r.description.clone().flatten().as_deref().and_then(one_line);
            let from = r.from.clone().flatten().filter(|f| crate::state::is_id(f));
            // (not a skipped record: it stands for every firing while the task ran, whoever asked)
            let run = if (description.is_some() || from.is_some()) && run.status != wire::TaskRunStatus::Skipped {
                server.tasks.stores.get_mut(&sid).unwrap().update(&run.id, |kept| {
                    kept.description = description;
                    kept.from = from;
                })
            } else {
                run
            };
            Ok(baude_wire::Outgoing::from(wire::TaskStarted { req, session: sid, run: run.shown(), ..Default::default() }))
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
            Ok(baude_wire::Outgoing::from(wire::TaskRunReply {
                req,
                session: sid.clone(),
                run: st.runs[&rid].shown(),
                // (each line as its run wrote it: its log's lines are the wire's TaskLogLine)
                log: Some(st.read_log(&rid, LOG_SHOWN)),
                bot: Some(s.meta.bot_name().map(str::to_owned)),
                pictures: pictures.then(|| st.pictures(&rid)),
                ..Default::default()
            }))
        }
        _ => Err(copy("host_errors.no_task")),
    }
}

/// task_bind for the Bot s: one of a task's variables bound (or not), and looked at at once for its warning.
fn bind(server: &mut Server, s: &mut Session, b: &wire::TaskBind, req: Req) -> Result<baude_wire::Outgoing, String> {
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
    match b.binding.clone().flatten().and_then(|given| taskvars::clean_binding(&given)) {
        None => {
            task.bindings.remove(&b.name);
        }
        Some(clean) => {
            task.bindings.insert(b.name.clone(), clean);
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
fn choices(server: &mut Server, conn: u64, s: &Session, c: &wire::TaskChoices, req: Req) -> Result<baude_wire::Outgoing, String> {
    let kind = crate::state::tag(&c.r#type);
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
    Ok(baude_wire::Outgoing::from(wire::TaskChoicesReply {
        req,
        session: s.session_id().to_owned(),
        r#type: Some(kind),
        choices: Some(got),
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
    payload: Event,
    given: &Given,
    by: Option<crate::meta::StartedBy>,
    waited: bool,
    script: Option<String>,
    stop_on: Vec<String>,
) -> Result<KeptRun, String> {
    let sid = s.session_id().to_owned();
    let started_by = s.meta.started_by.clone();
    let dir = server.dir.clone();
    store(&mut server.tasks, &dir, s);
    let (inputs, missing) = if task.id == INLINE {
        (loose(given), Vec::new())
    } else {
        fill(task, &payload, trigger.and_then(|t| t.fills.as_ref()), given)?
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
        payload: (!payload.is_empty()).then_some(payload),
        inputs: Some(inputs),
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
                .map(|x| format!("{}: {}", crate::state::tag(&x.kind), x.text))
                .collect::<Vec<_>>()
                .join("\n");
            say_with("tasks.handed", &[("error", why.clone().unwrap_or_default().into()), ("log", fenced(&tail).into())])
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
                wire::TaskLogLine {
                    variable: Some(name.clone()),
                    ..log_line(
                        LogKind::Warning,
                        &say_with("tasks.variable_warning", &[("name", name.into()), ("warning", w.into())]),
                    )
                },
            );
        }
    }
    said
}

/// What a run that finished says to its Bot: the head and table, that nothing's asked, then its last say(), else
/// the end of its output.
fn finished_text(st: &Store, task: &KeptTask, rid: &str) -> String {
    let log: Vec<wire::TaskLogLine> = st
        .read_log(rid, 200)
        .into_iter()
        .filter(|x| matches!(x.kind, LogKind::Say | LogKind::Out | LogKind::Err))
        .collect();
    let end = if let Some(last) = log.iter().rfind(|x| x.kind == LogKind::Say) {
        say_with("tasks.finished_said", &[("text", tail(&last.text, ENDING_MAX).into())])
    } else if !log.is_empty() {
        let lines: Vec<&str> = log[log.len().saturating_sub(LOG_ENDING)..].iter().map(|x| x.text.as_str()).collect();
        say_with("tasks.finished_output", &[("text", tail(&lines.join("\n"), ENDING_MAX).into())])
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
    let sender = wire::StoredSender {
        kind: wire::StoredSenderKind::Host,
        name: Some(sender_name(&task.name)),
        host: Some(server.id().to_owned()),
        host_name: Some(server.name().to_owned()),
        session: Some(sid.to_owned()),
        task: Some(task.id.clone()),
        run: Some(rid.to_owned()),
        ..Default::default()
    };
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
        let bot = bot_of(&server, &rid, token);
        let bot_json = serde_json::to_string(&bot).unwrap_or_default();
        let script_dir = server.checkout.join("sdk/python");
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
            .env("BAUDE_TASK_INPUTS", serde_json::to_string(&inputs).unwrap_or_default())
            .env("BAUDE_TASK_PAYLOAD", serde_json::to_string(&run.payload.clone().unwrap_or_default()).unwrap_or_default())
            .env("BAUDE_TASK_NAME", &task.name)
            .env("BAUDE_WIRE_VERSION", baude_wire::constants::VERSION.to_string())
            .env("BAUDE_TASK_VARS", serde_json::to_string(&taskvars::for_script(task, said)).unwrap_or_default())
            .env("PYTHONPATH", python_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &inputs {
            let said = match v {
                forms::FieldValue::Text(t) => t.clone(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            command.env(format!("BAUDE_IN_{}", k.to_uppercase()), said);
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
                tokio::spawn(read(host.clone(), sid.to_owned(), rid.clone(), LogKind::Out, out))
            }),
            child.stderr.take().map(|err| {
                tokio::spawn(read(host.clone(), sid.to_owned(), rid.clone(), LogKind::Err, err))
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
    kind: LogKind,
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
        line(&mut server, &sid, &rid, log_line(kind, &text));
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
fn line(server: &mut Server, sid: &str, rid: &str, said: wire::TaskLogLine) {
    let Some(st) = server.tasks.stores.get(sid) else {
        return;
    };
    let (kind, text) = (said.kind, said.text.clone());
    let text = text.as_str();
    st.log(rid, said);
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
    // (their questions still in their Bots' queues: nothing would take the answers once the host's back)
    let asked: Vec<(String, String)> = server.tasks.waiting.iter()
        .flat_map(|(sid, keys)| keys.iter().map(move |k| (sid, k)))
        .filter_map(|(sid, k)| server.tasks.waits.get(k).filter(|w| w.queued).map(|w| (sid.clone(), w.said.clone())))
        .collect();
    for (sid, said) in asked {
        unqueue(server, &sid, &said);
    }
}

/// The question said taken out of the queue of the chat sid, if it's still there.
fn unqueue(server: &mut Server, sid: &str, said: &str) {
    let Some(mut s) = server.sessions.remove(sid) else { return };
    let wire::ChatQueue { turns, upto, .. } = sessions::queue(&s);
    if turns.iter().any(|t| t.id == said) {
        let rest: Vec<wire::QueuedMessage> = turns.into_iter().filter(|t| t.id != said).collect();
        let _ = sessions::put_queue(server, &mut s, &rest, upto.flatten().as_deref(), None);
    }
    server.sessions.insert(sid.to_owned(), s);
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

/// What masks a run's secrets in an Inbox ask of its: its body, title, buttons, form and its pictures' names.
pub(crate) struct AskMask {
    secrets: Vec<String>,
}

/// The mask for the asks of the Bot sid's run rid, if it has secrets.
pub(crate) fn ask_mask(server: &Server, sid: &str, rid: &str) -> Option<AskMask> {
    let secrets = server.tasks.stores.get(sid)?.secrets.get(rid).filter(|s| !s.is_empty())?;
    Some(AskMask { secrets: secrets.clone() })
}

impl AskMask {
    pub fn text(&self, text: &str) -> String {
        mask_text(text, &self.secrets)
    }

    /// A picture's name: its secrets said as "secret", not masked out.
    pub fn name(&self, name: &str) -> String {
        self.text(name).replace(MASK, "secret")
    }

    /// A body, its pictures' links (named) renamed as they are, then masked.
    pub fn body<'a>(&self, body: &str, names: impl Iterator<Item = &'a str>) -> String {
        let mut body = body.to_owned();
        for name in names {
            let named = self.name(name);
            if named != name {
                body = body.replace(&format!("]({name})"), &format!("]({named})"));
            }
        }
        self.text(&body)
    }

    pub fn button(&self, b: &wire::InboxButton) -> wire::InboxButton {
        wire::InboxButton {
            label: self.text(&b.label),
            picture: b.picture.clone().map(|p| p.map(|p| self.name(&p))),
            ..b.clone()
        }
    }

    pub fn form(&self, form: &[wire::TaskField]) -> Vec<wire::TaskField> {
        mask_form(form, &self.secrets)
    }
}

/// A line in the run rid's log, if it's one of the Bot sid's runs.
/// values: an answer's, as the wire's TaskLogLine has them (the schema's any JSON).
pub(crate) fn run_log(
    server: &Server,
    sid: &str,
    rid: &str,
    kind: LogKind,
    text: &str,
    values: Option<&forms::Values>,
) {
    if let Some(st) = server.tasks.stores.get(sid)
        && st.runs.contains_key(rid)
    {
        st.log(rid, wire::TaskLogLine { values: values.map(|v| Some(forms::wire_values(v))), ..log_line(kind, text) });
    }
}

/// A run waiting for input as one of its Inbox asks waits (on), or not any more.
pub(crate) fn run_waiting(server: &mut Server, rid: &str, on: bool) {
    waiting(server, rid, on);
}

// ---------------------------------------------------------------------------------------------------- a script's

/// The run a script names, if its token is right: its Bot's id.
fn held_sid(server: &Server, run: &str, token: &str) -> Option<String> {
    let h = server.tasks.running.get(run)?;
    // (compared in constant time, as secrets.compare_digest)
    let (a, b) = (token.as_bytes(), h.token.as_bytes());
    let differ = a.len() != b.len() || a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) != 0;
    (!differ).then(|| h.sid.clone())
}

/// Is a run going here, its token right (decide's check)?
#[allow(dead_code)] // (decide's, when its module is ported: BaudeInternal#603)
pub(crate) fn held(server: &Server, run: &str, token: &str) -> bool {
    held_sid(server, run, token).is_some()
}

/// The Bot whose run a task's script names (by its run and token), if it's going here and its token's right.
pub(crate) fn bot_of(server: &Server, run: &str, token: &str) -> Option<RunBot> {
    let sid = held_sid(server, run, token)?;
    let name = server
        .sessions
        .get(&sid)
        .and_then(|s| s.meta.bot_name().filter(|n| !n.is_empty()).map(str::to_owned))
        .unwrap_or_else(|| "Bot".to_owned());
    Some(RunBot { id: sid, name, host: server.id().to_owned() })
}

/// The Bot a task's run is of: its script's (BAUDE_TASK_BOT), and its connection's own browser and terminals.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct RunBot {
    pub id: String,
    pub name: String,
    pub host: String,
}

/// A connection that's a task's script: its run, and the Bot it acts as.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ScriptConn {
    pub run: String,
    pub bot: RunBot,
}

/// A hello with a task's {run, token}: the connection its run's Bot's from now on (who started its Bot's chat, to
/// judge it as), or refused.
pub(crate) fn hello(
    server: &mut Server,
    conn: u64,
    task: &wire::HelloTask,
    req: Req,
) -> Result<Option<crate::meta::StartedBy>, wire::Error> {
    let Some(bot) = bot_of(server, &task.run, &task.token) else {
        return Err(crate::server::refusal(
            req,
            wire::ErrorCode::AccessDenied,
            "access denied",
            say("host_errors.no_task_token", &[]),
        ));
    };
    let sid = bot.id.clone();
    if let Some(c) = server.connections.get_mut(&conn) {
        c.task = Some(ScriptConn { run: task.run.clone(), bot });
        c.acting = Some(sid.clone());
    }
    Ok(server.sessions.get(&sid).and_then(|s| s.meta.started_by.clone()))
}

/// task_report and task_ask, a task's script's on this machine's socket (None: answered later, by itself).
pub(crate) fn script_op(server: &mut Server, conn: u64, request: &Request) -> Option<baude_wire::Outgoing> {
    let req = request.req().cloned().map(Some);
    if server
        .connections
        .get(&conn)
        .is_some_and(|c| c.origin.is_some())
    {
        return Some(crate::server::denied(req, "shell").into());
    }
    let ask = match request {
        Request::TaskReport(r) => {
            return Some(match report(server, r) {
                Ok(()) => wire::TaskReported { req, ..Default::default() }.into(),
                Err(e) => crate::server::failed(req, e).into(),
            });
        }
        Request::TaskAsk(a) => a.clone(),
        _ => return None,
    };
    let host = host_of(server)?;
    tokio::spawn(async move {
        let answer: baude_wire::Outgoing = match script_ask(&host, &ask).await {
            Ok((said, values)) => wire::TaskAnswer {
                req,
                text: said,
                values: Some(values.as_ref().map(forms::wire_values)),
                ..Default::default()
            }
            .into(),
            Err(e) => crate::server::failed(req, e).into(),
        };
        host.lock().unwrap().send(conn, answer);
    });
    None
}

fn report(server: &mut Server, r: &wire::TaskReport) -> Result<(), String> {
    let sid = held_sid(server, &r.run, &r.token).ok_or_else(|| copy("host_errors.no_run"))?;
    let rid = r.run.clone();
    let Some(st) = server.tasks.stores.get_mut(&sid) else {
        return Err(copy("host_errors.no_run"));
    };
    if let Some(secret) = &r.secret {
        if st.keep_secret(&rid, secret)? {
            crate::inbox::masked(server, &sid, &rid);
        } else {
            st.log(&rid, log_line(LogKind::Warning, &say_with("tasks.secret_short", &[("n", SECRET_MIN.into())])));
        }
    }
    let Some(st) = server.tasks.stores.get_mut(&sid) else {
        return Err(copy("host_errors.no_run"));
    };
    let pictures = r.pictures.clone().unwrap_or_default();
    if r.say.is_none() && pictures.is_empty() {
        return Ok(());
    }
    let (mut shown, mut why) = (None, None);
    if !pictures.is_empty() {
        match st.keep_pictures(&rid, &pictures) {
            Ok(got) => shown = Some(got),
            Err(e) => why = Some(e),
        }
    }
    let text = r.say.clone().unwrap_or_default();
    line(server, &sid, &rid, wire::TaskLogLine { pictures: shown, ..log_line(LogKind::Say, &text) });
    if let (Some(why), Some(st)) = (why, server.tasks.stores.get(&sid)) {
        st.log(&rid, log_line(LogKind::Warning, &say_with("tasks.pictures_not_kept", &[("why", why.into())])));
    }
    Ok(())
}

/// task_ask's answer (text, values), once its Bot's answered it.
async fn script_ask(host: &Host, a: &wire::TaskAsk) -> Result<(String, Option<forms::Values>), String> {
    let rid = a.run.clone();
    let error = a.error == Some(true);
    let (sid, form, text, name, tool) = {
        let mut server = host.lock().unwrap();
        let sid = held_sid(&server, &a.run, &a.token).ok_or_else(|| copy("host_errors.no_run"))?;
        let form = a
            .form
            .iter()
            .flatten()
            .map(forms::clean_typed_field)
            .collect::<Result<Vec<_>, _>>()?;
        let text = a.text.clone();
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
        if error {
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
        error,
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
        return Ok((said, if form.is_empty() { None } else { values }));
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
    let server = host.lock().unwrap();
    if let Some(st) = server.tasks.stores.get(&sid) {
        st.log(
            &rid,
            wire::TaskLogLine { values: values_of(values.as_ref()), ..log_line(LogKind::Answer, &values_said(values.as_ref())) },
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
) -> (String, bool, Option<forms::Values>) {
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
            return (copy("host_errors.no_run"), true, None);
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
                    None,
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
) -> (String, bool, Option<forms::Values>) {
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
                None,
            );
        }
        let st = server.tasks.stores.get_mut(sid).unwrap();
        let text = st.mask_str(rid, &text);
        let form = st.mask_form(rid, &form);
        st.log(rid, wire::TaskLogLine { error: error.then_some(Some(true)), ..log_line(LogKind::Ask, &text) });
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
                values: None,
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
            return (why, failed, None);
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
                wire::TaskLogLine {
                    error: w.failed.then_some(Some(true)),
                    ..log_line(LogKind::Answer, w.text.as_deref().unwrap_or_default())
                },
            );
        } else if tool {
            st.log(
                rid,
                wire::TaskLogLine {
                    values: values_of(w.values.as_ref()),
                    ..log_line(LogKind::Answer, &values_said(w.values.as_ref()))
                },
            );
        }
    }
    publish(&server.tasks);
    (w.text.unwrap_or_default(), w.failed, w.values)
}

/// said sent the Bot sid and waited for: None, or (why, true) if it couldn't be sent. At a turn, it's put in the
/// Bot's queue at once and sent as the turn ends; its subscription out, as that's back.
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
        let sender = wire::Sender {
            kind: wire::SenderKind::Host,
            name: Some(sender_name(name)),
            host: Some(server.id().to_owned()),
            host_name: Some(server.name().to_owned()),
            session: Some(sid.to_owned()),
            task: Some(tid.to_owned()),
            run: Some(rid.to_owned()),
            ..Default::default()
        };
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
            let _ = sessions::put_off(&server, &mut s, said_id, said, Some(sender), crate::agent_access::Writer::Host);
            server.sessions.insert(sid.to_owned(), s);
        } else {
            server.sessions.insert(sid.to_owned(), s);
            let sent = sessions::take_or_wait(&mut server, sid, said_id, said, Some(sender), crate::agent_access::Writer::Host);
            // (its subscription out: in its queue, as at a turn)
            server.tasks.waits.get_mut(&key).unwrap().queued = matches!(sent, Ok(true));
            if let Err(e) = sent {
                if let Some(list) = server.tasks.waiting.get_mut(sid) {
                    list.retain(|k| *k != key);
                }
                if let Some(st) = server.tasks.stores.get(sid) {
                    st.log(rid, log_line(LogKind::Answer, &e));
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
                sessions::queue(s).turns.iter().any(|t| t.id == said_id)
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
    if queued {
        unqueue(&mut server, sid, &said_id);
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
fn answer(server: &mut Server, s: &Session, a: &wire::AnswerTask, req: Req) -> Result<baude_wire::Outgoing, String> {
    let sid = s.session_id();
    let rid = a.run.as_str();
    let key = server.tasks.waiting.get(sid).and_then(|keys| {
        keys.iter().copied().find(|k| {
            server
                .tasks
                .waits
                .get(k)
                .is_some_and(|w| rid == w.run && w.tool)
        })
    });
    let Some(key) = key else {
        return Err(say_with(
            "host_errors.task_not_asking",
            &[("run", rid.into())],
        ));
    };
    let w = server.tasks.waits.get_mut(&key).unwrap();
    let (mut values_map, mut said) = (None, String::new());
    if !w.form.is_empty() {
        // (the answer as given: the schema's object of any JSON, read field by field as the form takes it)
        let given = Value::Object(a.answer.clone().unwrap_or_default().into_iter().collect());
        let got = answered(&given, &w.form);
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
        said = a.text.clone().unwrap_or_default();
        if said.trim().is_empty() {
            w.refused = Some(copy("tasks.answer_no_text"));
            return Err(not_as_asked(&copy("tasks.answer_no_text")));
        }
    }
    w.answered = true;
    w.values = values_map.clone();
    w.text = Some(said.clone());
    w.done = true;
    let name = w.name.clone();
    if let Some(list) = server.tasks.waiting.get_mut(sid) {
        list.retain(|k| *k != key);
    }
    publish(&server.tasks);
    Ok(wire::TaskAnswered {
        req,
        session: sid.to_owned(),
        run: rid.to_owned(),
        task: name,
        text: values_map.is_none().then_some(said),
        values: values_map.as_ref().map(forms::wire_values),
        ..Default::default()
    }
    .into())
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
pub(crate) fn turn_over(server: &mut Server, sid: &str, result: &str, failed: bool) {
    let result = result.to_owned();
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
pub(crate) fn unqueued(server: &mut Server, sid: &str, ids: &[String]) {
    for k in server.tasks.waiting.get(sid).cloned().unwrap_or_default() {
        if let Some(w) = server.tasks.waits.get_mut(&k)
            && ids.iter().any(|i| *i == w.said)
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
    /// Who ran it (a mesh member), as its Held keeps it.
    pub by: Option<crate::meta::StartedBy>,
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
pub(crate) fn chat_over(server: &mut Server, s: &mut Session, said: &str, over: &str) {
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
            wire::TaskLogLine {
                session: Some(s.session_id().to_owned()),
                over: given::read_as(&Value::String(over.to_owned())).ok(),
                error: (over != "finished").then_some(Some(true)),
                ..log_line(LogKind::Agent, &text)
            },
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
                // (its subscription out: kept till it's back)
                let out = sessions::queue_paused(&dir, b);
                if b.deleting.is_none() && !b.busy && !b.meta.archived && !out {
                    let c = &server.sessions[cid];
                    let sender = wire::Sender {
                        kind: wire::SenderKind::Subagent,
                        name: Some(c.title().unwrap_or_default()),
                        host: Some(server.id().to_owned()),
                        host_name: Some(server.name().to_owned()),
                        session: Some(cid.to_owned()),
                        bot: Some(bot.clone()),
                        task: Some(came.run.task.clone()),
                        task_name: Some(came.run.name.clone().unwrap_or_default()),
                        run: Some(came.run.run.clone()),
                        over: Some(match report.over.as_str() {
                            "stopped" => wire::SenderOver::Stopped,
                            "failed" => wire::SenderOver::Failed,
                            _ => wire::SenderOver::Finished,
                        }),
                    };
                    let value = json!({"type": "user", "uuid": report.id, "message": {"role": "user", "content": report.text}});
                    let sent = sessions::take_input(&mut server, &bot, value, Some(sender.clone()));
                    match sent {
                        Err(e) => {
                            eprintln!("baude-server: telling {bot} what {cid} said: {e}");
                            let key = ("error".to_owned(), at.clone().unwrap_or_default());
                            if said.insert(key) {
                                let note = say_with(
                                    "tasks.agent_not_told",
                                    &[
                                        ("bot", (bot_name(&server, &bot)).into()),
                                        ("name", sender.name.clone().into()),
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
                } else if !out && begun.elapsed().as_secs_f64() > BUSY_SAID_S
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
            st.log(rid, log_line(LogKind::Status, note));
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
                        let payload: Event = [("time".to_owned(), iso_minutes(at))].into_iter().collect();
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
                    &Given::new(),
                    None,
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
                    &Given::new(),
                    None,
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

/// Whether a chat's transcript names a file as a background task's output (its start or end): read no further than
/// where it does.
fn names_output(transcript: &Path, file: &str) -> bool {
    let Ok(mut lines) = FileLines::open(transcript, 0) else {
        return false;
    };
    while let Some(line) = lines.next_whole() {
        let line = String::from_utf8_lossy(line);
        let mut rest = &*line;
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
            if !name.is_empty() && name == file {
                return true;
            }
            rest = &rest[next..];
        }
    }
    false
}

/// task_output: the last part of a background task's output file, one its chat's transcript names, not any file.
/// Read off the host's lock (a transcript can be hundreds of MB), and answered then.
pub(crate) fn task_output(server: &Server, conn: u64, o: &wire::TaskOutput) -> Option<baude_wire::Outgoing> {
    let session = server.sessions.get(&o.session);
    if let Some(s) = session
        && server
            .connections
            .get(&conn)
            .is_some_and(|c| c.origin.is_some())
        && !server.allowed(conn, "manage_read", Some(s))
    {
        return Some(crate::server::denied(o.req.clone(), "manage_read").into());
    }
    let finder = session.map(|s| s.transcript_finder(&server.dir));
    let tx = server.connections.get(&conn)?.tx.clone();
    let o = o.clone();
    tokio::task::spawn_blocking(move || {
        let transcript = finder.and_then(|f| f.find());
        crate::server::send_on(&tx, output_of(transcript.as_deref(), &o));
    });
    None
}

fn output_of(transcript: Option<&Path>, o: &wire::TaskOutput) -> baude_wire::Outgoing {
    let req = o.req.clone();
    let named = transcript.is_some_and(|t| names_output(t, &o.path));
    let path_str = Some(o.path.clone());
    if !named {
        return baude_wire::Outgoing::from(wire::File {
            req,
            path: path_str,
            error: Some("not a background task's output in that session".into()),
            ..Default::default()
        });
    }
    let p = PathBuf::from(&o.path);
    let limit = o.limit.as_ref().and_then(baude_wire::Integer::as_i64).filter(|l| *l != 0).unwrap_or(4000);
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
        Ok((size, data)) => baude_wire::Outgoing::from(wire::File {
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
            baude_wire::Outgoing::from(wire::File {
                req,
                path: path_str,
                error: Some(strerror),
                ..Default::default()
            })
        }
    }
}

#[cfg(test)]
mod output_tests {
    use super::*;

    #[test]
    fn a_log_is_fenced_past_its_own_fences() {
        assert_eq!(super::fenced("in <module>"), "```\nin <module>\n```");
        assert_eq!(super::fenced("a\n````\nb"), "`````\na\n````\nb\n`````");
    }

    #[test]
    fn a_background_tasks_output_is_read_if_its_chat_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let (chat, file) = (dir.path().join("chat.jsonl"), dir.path().join("b1.output"));
        let file = file.to_str().unwrap();
        fs::write(file, "said").unwrap();
        fs::write(
            &chat,
            format!("{{}}\nOutput is being written to: /a/b.output. <output-file>\n<output-file> {file} </output-file>\nOutput is being written to: /late"),
        )
        .unwrap();
        assert!(names_output(&chat, "/a/b.output") && names_output(&chat, file));
        // (a line still being written, what's in no line, no file, and no chat)
        assert!(!names_output(&chat, "/late") && !names_output(&chat, "/etc/passwd") && !names_output(&chat, ""));
        let of = |chat: Option<&Path>| match output_of(chat, &wire::TaskOutput { path: file.into(), ..Default::default() }) {
            baude_wire::Outgoing::File(f) => (f.data, f.error.is_some()),
            _ => panic!("not a file"),
        };
        assert_eq!(of(Some(&chat)), (Some(STANDARD.encode("said")), false));
        assert_eq!(of(None), (None, true));
    }
}

#[cfg(test)]
mod kept_tests {
    use super::*;

    use crate::given::what_it_says as said;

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

    /// A Bot's kept tasks and runs read back as a host starting reads them: every one, numbers and all.
    #[test]
    fn a_store_reads_back_what_it_kept() {
        let folder = std::env::temp_dir().join(format!("baude-store-{}", uuid::Uuid::new_v4().simple()));
        let task = KeptTask {
            id: "t1".into(),
            name: "Echo".into(),
            runtime: wire::TaskRuntime::Shell,
            timeout_s: Some(120),
            triggers: vec![KeptTrigger {
                id: "s".into(),
                kind: wire::TaskTriggerKind::Schedule,
                every: Some(30),
                next: Some(1.5),
                ..Default::default()
            }],
            ..Default::default()
        };
        let run = KeptRun {
            id: "r1".into(),
            task: "t1".into(),
            status: wire::TaskRunStatus::Done,
            started: 1.25,
            inputs: Some([("n".to_owned(), forms::FieldValue::Number(4.into()))].into_iter().collect()),
            payload: Some([("time".to_owned(), "09:00".to_owned())].into_iter().collect()),
            ..Default::default()
        };
        let mut st = Store::open(folder.clone());
        st.tasks.push(task.clone());
        st.save();
        st.put_run(run.clone());
        let again = Store::open(folder.clone());
        assert_eq!(again.tasks, vec![task]);
        assert_eq!(again.runs.get("r1"), Some(&run));
        let _ = fs::remove_dir_all(folder);
    }
}

#[cfg(test)]
mod task_request {
    use super::*;

    #[test]
    fn a_tasks_script_is_sent_only_when_asked_for() {
        // (P505: the task request's script: true, so a Bot can read a task's script)
        let folder = tempfile::tempdir().unwrap();
        let task = KeptTask { id: "t1".into(), name: "Echo".into(), runtime: wire::TaskRuntime::Shell, ..Default::default() };
        let st = Store::open(folder.path().to_owned());
        let path = st.script_path(&task);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "echo hi\n").unwrap();
        let tasks = Tasks::default();
        assert_eq!(shown(&tasks, &st, &task, true).script, Some(Some("echo hi\n".into())));
        assert_eq!(shown(&tasks, &st, &task, false).script, None, "a listing doesn't carry scripts");
    }

    #[test]
    fn a_run_kept_with_a_dry_mark_loses_it() {
        // (P499: no runs with dummy answers; one an older host kept as dry reads as a run, its mark gone)
        let mut kept = serde_json::to_value(KeptRun { id: "r1".into(), task: "t1".into(), ..Default::default() }).unwrap();
        kept["dry"] = json!(true);
        let run: KeptRun = serde_json::from_value(kept).unwrap();
        let again = serde_json::to_value(&run).unwrap();
        assert!(again.get("dry").is_none(), "{again}");
        assert!(serde_json::to_value(wire::TaskRun::default()).unwrap().get("dry").is_none(), "the wire has no dry mark");
    }
}

#[cfg(test)]
mod shell_leave {
    use super::*;

    #[test]
    fn running_binding_or_setting_a_task_needs_shell() {
        let op = |v: serde_json::Value| -> Request { Request::decode(&v).unwrap_or_else(|e| panic!("{v}: {e}")) };
        assert!(needs_shell(&op(serde_json::json!({"op": "run_task", "session": "s", "id": "t1"}))));
        assert!(needs_shell(&op(serde_json::json!({"op": "task_bind", "session": "s", "id": "t1", "name": "n"}))));
        assert!(needs_shell(&op(serde_json::json!({"op": "tasks", "session": "s", "set": {"id": "t1", "name": "x"}}))));
        assert!(!needs_shell(&op(serde_json::json!({"op": "tasks", "session": "s"}))), "a listing");
        assert!(!needs_shell(&op(serde_json::json!({"op": "task", "session": "s", "id": "t1"}))));
    }
}

#[cfg(test)]
mod stop_on_kept {
    use super::*;

    /// P927 / P933: a task's stop_on is kept as given (each once), a text or a list of them; one that isn't a text, an
    /// empty or overlong one, or too many, is refused.
    #[test]
    fn stop_on_is_kept_as_given_or_refused() {
        let given = |v: serde_json::Value| serde_json::from_value::<StopOnGiven>(v).unwrap();
        assert_eq!(clean_stop_on(None).unwrap(), Vec::<String>::new());
        assert_eq!(clean_stop_on(Some(&given(json!("FAILED")))).unwrap(), ["FAILED"]);
        assert_eq!(clean_stop_on(Some(&given(json!(["Error", "error", "Error"])))).unwrap(), ["Error", "error"], "as given, case and all, each once");
        assert!(clean_stop_on(Some(&given(json!(["ok", 3])))).is_err(), "not a text");
        assert!(clean_stop_on(Some(&given(json!([""])))).is_err(), "empty");
        assert!(clean_stop_on(Some(&given(json!("x".repeat(STOP_ON_LEN + 1))))).is_err(), "too long");
        let many: Vec<String> = (0..=STOP_ON_MAX).map(|i| i.to_string()).collect();
        assert!(clean_stop_on(Some(&given(json!(many)))).is_err(), "too many");
        assert!(clean_stop_on(Some(&given(json!({"a": 1})))).is_err(), "not a text or a list");
    }
}

#[cfg(test)]
mod description_tests {
    #[test]
    fn a_description_is_kept_as_one_short_line() {
        assert_eq!(super::one_line("  \n  Checks the deploy  \nmore"), Some("Checks the deploy".to_owned()));
        assert_eq!(super::one_line("   "), None);
        let long = "é".repeat(200);
        let kept = super::one_line(&long).unwrap();
        assert_eq!(kept.chars().count(), super::DESCRIPTION_MOST + 1);
        assert!(kept.ends_with('…'));
    }
}
