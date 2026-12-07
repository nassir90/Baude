//! A chat whose turn a usage limit stopped, carried on by its host once the limit resets, as baudelib/hostresume.py
//! does it: where its subscription has Auto Resume on Reset on, the turn's end keeps when (resume_at, in the chat's
//! meta) and the host sends it MESSAGE then. A subscription that disabled itself as it was exhausted is enabled again
//! as its limit resets (due). Resumes that keep failing back off and stop after MAX_RUNS till a turn succeeds.

use std::{collections::HashMap, sync::Mutex, time::Duration};

use serde_json::{Value, json};

use crate::{
    server::{Host, Server},
    state::{Session, now},
};
use baude_accounts as store;

const MARGIN: f64 = 60.0;
const MAX_RUNS: i64 = 3;
const BACKOFF: f64 = 300.0;
const EXHAUSTED_FOR: f64 = 5.0;

type Family = (String, Option<&'static str>);

/// (subscription, model family) -> (when the usage limit a turn ended on resets, when that was said).
static LIMIT_SAID: Mutex<Option<HashMap<Family, (f64, f64)>>> = Mutex::new(None);
/// (subscription, model family) -> (when worked out, the answer): exhausted's, kept EXHAUSTED_FOR.
static EXHAUSTED_SEEN: Mutex<Option<HashMap<Family, (f64, Option<Option<f64>>)>>> =
    Mutex::new(None);

fn log(text: &str) {
    eprintln!("baude-server: {text}");
}

/// Python's round(x): ties to even.
fn round(x: f64) -> f64 {
    x.round_ties_even()
}

/// When a chat is resumed (and a subscription enabled again) for a limit that resets at reset: a margin after it.
pub(crate) fn after(reset: f64) -> f64 {
    round(reset.max(now()) + MARGIN)
}

/// When the limit Claude Code's message says it hit resets ("… resets 3:20pm (Europe/Dublin)", "… resets Dec 1, 9am
/// (Europe/Dublin)"): the next such time in that zone, or None.
pub(crate) fn said_reset(text: &str, at: Option<f64>) -> Option<f64> {
    use jiff::{ToSpan, civil, tz::TimeZone};
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::RegexBuilder::new(
            r"resets\s+(?:(?P<month>[A-Z][a-z]{2})\s+(?P<day>\d{1,2}),?\s+)?(?P<hour>\d{1,2})(?::(?P<minute>\d{2}))?\s*(?P<half>am|pm)?\s*\((?P<zone>[A-Za-z_]+(?:/[A-Za-z_+\-0-9]+)*)\)",
        )
        .case_insensitive(true)
        .build()
        .unwrap()
    });
    let m = RE.captures(text)?;
    let zone = TimeZone::get(&m["zone"]).ok()?;
    let h: i64 = m["hour"].parse().ok()?;
    let hour = match m.name("half") {
        Some(half) => {
            h % 12
                + if half.as_str().eq_ignore_ascii_case("pm") {
                    12
                } else {
                    0
                }
        }
        None => h,
    };
    if hour > 23 {
        return None;
    }
    let minute: i64 = m
        .name("minute")
        .map_or(Some(0), |x| x.as_str().parse().ok())?;
    let stamp = jiff::Timestamp::from_microsecond((at.unwrap_or_else(now) * 1e6) as i64).ok()?;
    let here = stamp.to_zoned(zone.clone());
    let time = civil::time(hour as i8, minute as i8, 0, 0);
    let to = |date: civil::Date| date.to_datetime(time).to_zoned(zone.clone()).ok();
    let at = if let Some(month) = m.name("month") {
        let names = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let month = names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(month.as_str()))? as i8
            + 1;
        let day: i8 = m["day"].parse().ok()?;
        let date = civil::Date::new(here.year(), month, day).ok()?;
        let at = to(date)?;
        if at < here.checked_sub(1.day()).ok()? {
            to(civil::Date::new(here.year() + 1, month, day).ok()?)?
        } else {
            at
        }
    } else {
        let at = to(here.date())?;
        if at < here.checked_sub(5.minutes()).ok()? {
            at.checked_add(1.day()).ok()?
        } else {
            at
        }
    };
    Some(at.timestamp().as_microsecond() as f64 / 1e6)
}

/// When a Codex rate-limit snapshot's used-up windows reset (the latest; where none is at 100%, the latest of all).
pub(crate) fn codex_reset(snapshot: &Value) -> Option<f64> {
    let windows: Vec<&Value> = [&snapshot["primary"], &snapshot["secondary"]]
        .into_iter()
        .filter(|w| w.is_object())
        .collect();
    let full: Vec<&Value> = windows
        .iter()
        .copied()
        .filter(|w| w["usedPercent"].as_f64().unwrap_or(0.0) >= 100.0)
        .collect();
    let pick = if full.is_empty() { windows } else { full };
    pick.iter()
        .filter_map(|w| store::reset_time(&w["resetsAt"]))
        .reduce(f64::max)
}

fn family(key: &str, model: &Value) -> Family {
    (
        key.to_owned(),
        store::model_family(&store::key_provider(key), model.as_str()),
    )
}

fn auto_resume(key: &str) -> bool {
    store::auto_resume().contains(key)
}

fn auto_off(key: &str) -> Option<Option<f64>> {
    store::auto_off().get(key).copied()
}

/// Whether a subscription takes resumes: not disabled, or disabled by itself as it was exhausted.
fn allowed(key: &str) -> bool {
    !store::disabled(key) || auto_off(key).is_some()
}

/// Whether a chat's resume is still to go.
pub(crate) fn wanted(meta: &Value) -> bool {
    crate::accounts::subscription(meta).is_some_and(|key| auto_resume(&key) && allowed(&key))
}

/// A chat's resume kept for when its limit resets, as its subscription resumes its chats and it isn't a task's run's;
/// later where resumes in a row have failed, none after MAX_RUNS. When it's to be sent, or None.
pub(crate) fn keep(server: &mut Server, s: &mut Session, reset: Option<f64>) -> Option<f64> {
    let reset = reset?;
    let key = crate::accounts::subscription(&s.meta)?;
    if crate::state::truthy(&s.meta["ephemeral"])
        || crate::state::truthy(&s.meta["task_run"])
        || !auto_resume(&key)
        || !allowed(&key)
    {
        return None;
    }
    let tried = s.meta["resumed"].clone();
    let n = tried["n"].as_i64().unwrap_or(0);
    if n >= MAX_RUNS {
        log(&format!(
            "{}: its resume not kept: {n} in a row didn't get a turn through",
            s.session_id()
        ));
        return None;
    }
    let mut at = after(reset);
    if n > 0 {
        at = at.max(round(
            tried["at"].as_f64().unwrap_or(0.0) + BACKOFF * 2f64.powi(n as i32 - 1),
        ));
    }
    s.meta["resume_at"] = json!(at as i64);
    let _ = s.save(&server.dir);
    server.dirty = true;
    log(&format!(
        "{}: a usage limit stopped its turn: resumed at {at}",
        s.session_id()
    ));
    Some(at)
}

/// A turn's end: one that went through clears the resumes in a row; one a usage limit stopped has its chat's resume
/// kept for when the limit resets. reset: when its agent said the limit resets.
pub(crate) fn turn_over(server: &mut Server, s: &mut Session, reset: Option<f64>, msg: &Value) {
    let model = s.meta["model"].clone();
    if !crate::state::truthy(&msg["is_error"]) {
        if s.meta
            .as_object_mut()
            .and_then(|m| m.shift_remove("resumed"))
            .is_some()
        {
            let _ = s.save(&server.dir);
        }
        if let Some(key) = crate::accounts::subscription(&s.meta) {
            let f = family(&key, &model);
            if LIMIT_SAID
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .remove(&f)
                .is_some()
            {
                EXHAUSTED_SEEN
                    .lock()
                    .unwrap()
                    .get_or_insert_with(HashMap::new)
                    .remove(&f);
                server.dirty = true;
            }
        }
        return;
    }
    let reset = reset.or_else(|| msg["result"].as_str().and_then(|r| said_reset(r, None)));
    let (Some(reset), Some(key)) = (reset, crate::accounts::subscription(&s.meta)) else {
        return;
    };
    let f = family(&key, &model);
    LIMIT_SAID
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(f.clone(), (reset, now()));
    EXHAUSTED_SEEN
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .remove(&f);
    server.dirty = true;
    if auto_off(&key) == Some(None) {
        let _ = store::mark_auto_off(&key, Some(after(reset)));
    }
    keep(server, s, Some(reset));
}

fn spent(dir: &std::path::Path, key: &str, model: Option<&str>) -> Option<Vec<store::Limit>> {
    let read = crate::accounts::last_usage().remove(key);
    let seen = crate::accounts::seen_limits(dir, key);
    let provider = store::key_provider(key);
    [read.map(|r| r.1), seen.map(|s| s.0)]
        .into_iter()
        .flatten()
        .find(|l| store::limits_exhausted(l, &provider, model))
}

/// Whether a subscription is exhausted for model, and till when: None where it isn't, else Some(resets).
pub(crate) fn exhausted(dir: &std::path::Path, key: &str, model: &Value) -> Option<Option<f64>> {
    let t = now();
    let f = family(key, model);
    if let Some((at, answer)) = EXHAUSTED_SEEN
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(&f)
        && t - at < EXHAUSTED_FOR
    {
        return *answer;
    }
    let provider = store::key_provider(key);
    let off = auto_off(key);
    let limits = spent(dir, key, model.as_str());
    let mut said = LIMIT_SAID
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(&f)
        .copied();
    let read = crate::accounts::last_usage().remove(key);
    if let (Some(s), Some(r)) = (said, &read)
        && r.0 > s.1
        && !store::limits_exhausted(&r.1, &provider, model.as_str())
    {
        said = None; // (read since, and not exhausted: it reset early)
    }
    let times: Vec<f64> = [
        said.map(|s| s.0),
        off.flatten(),
        limits
            .as_ref()
            .and_then(|l| store::limits_reset(l, &provider, model.as_str())),
    ]
    .into_iter()
    .flatten()
    .filter(|x| *x > t)
    .collect();
    let answer = if let Some(m) = times.into_iter().reduce(f64::max) {
        Some(Some(m))
    } else if off.is_some() {
        Some(None)
    } else {
        None
    };
    EXHAUSTED_SEEN
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(f, (t, answer));
    answer
}

/// What a session's listing says of its subscription's exhaustion: (account_exhausted, account_resets).
pub(crate) fn listed(dir: &std::path::Path, meta: &Value) -> (bool, Value) {
    if crate::state::truthy(&meta["draft"]) && crate::state::truthy(&meta["spawned_by"]) {
        return (false, Value::Null);
    }
    match crate::accounts::subscription(meta).and_then(|key| exhausted(dir, &key, &meta["model"])) {
        Some(resets) => (true, resets.map_or(Value::Null, serde_json::Value::from)),
        None => (false, Value::Null),
    }
}

/// The subscriptions' switches changed: exhaustion worked out again.
pub(crate) fn forget() {
    EXHAUSTED_SEEN
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .clear();
}

/// A chat's resume let go of.
pub(crate) fn drop_resume(server: &mut Server, s: &mut Session) {
    if s.meta
        .as_object_mut()
        .and_then(|m| m.shift_remove("resume_at"))
        .is_some()
    {
        let _ = s.save(&server.dir);
        server.dirty = true;
    }
}

/// The subscriptions' switches changed: the resumes no longer wanted let go of.
pub(crate) fn switched(server: &mut Server) {
    forget();
    let ids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| !s.meta["resume_at"].is_null() && !wanted(&s.meta))
        .map(|(k, _)| k.clone())
        .collect();
    for id in ids {
        let Some(mut s) = server.sessions.remove(&id) else {
            continue;
        };
        drop_resume(server, &mut s);
        server.sessions.insert(id, s);
    }
    server.dirty = true;
}

/// Each subscription that disabled itself enabled again as its limit's reset (the accounts store read and written, so
/// not under the server's lock): (the seconds till the next of those, or None; whether one was).
fn reenable() -> (Option<f64>, bool) {
    let t = now();
    let mut wait: Option<f64> = None;
    let mut enabled = false;
    for (key, until) in store::auto_off() {
        let Some(until) = until else { continue };
        if until > t {
            wait = Some(wait.map_or(until - t, |w| w.min(until - t)));
            continue;
        }
        let _ = store::set_switch(&key, Some(false), None);
        log("a subscription's usage limit has reset: enabled again");
        enabled = true;
    }
    // (the switches read again now, off the lock, so wanted() under it finds them in the store's cache)
    let _ = store::auto_resume();
    (wait, enabled)
}

/// After reenable() (enabled: whether it enabled one), each chat whose resume's due sent MESSAGE; the seconds till the
/// next, or None.
fn due(server: &mut Server, enabled: bool) -> Option<f64> {
    if server.stopped {
        return None;
    }
    let t = now();
    let mut waits = vec![];
    if enabled {
        switched(server);
    }
    let due: Vec<String> = server
        .sessions
        .iter()
        .filter_map(|(id, s)| {
            let at = s.meta["resume_at"]
                .as_f64()
                .filter(|_| !s.meta["resume_at"].is_boolean())?;
            if at > t {
                waits.push(at - t);
                None
            } else {
                Some(id.clone())
            }
        })
        .collect();
    for id in due {
        send(server, &id);
    }
    waits.into_iter().reduce(f64::min)
}

/// A chat's resume due: MESSAGE sent it as its user's would be, unless something's going in it, it isn't wanted now,
/// or it's archived or going.
fn send(server: &mut Server, id: &str) {
    let Some(mut s) = server.sessions.remove(id) else {
        return;
    };
    drop_resume(server, &mut s);
    let skip = s.busy
        || s.deleting.is_some()
        || crate::state::truthy(&s.meta["archived"])
        || !wanted(&s.meta);
    let busy = s.busy;
    let queued = s.meta["queue"]["turns"]
        .as_array()
        .is_some_and(|t| !t.is_empty());
    if !skip && queued {
        // (what was queued while it was out carries it on: one turn, not two)
        s.meta.as_object_mut().unwrap().shift_remove("queue_paused");
        let _ = crate::sessions::send_queue(server, &mut s);
    }
    server.sessions.insert(id.to_owned(), s);
    if skip {
        return log(&format!(
            "{id}: its resume not sent: {}",
            if busy { "busy" } else { "not wanted now" }
        ));
    }
    if queued {
        return;
    }
    let message = crate::wording::say("limit_resume.message", &[]);
    let value = json!({"type": "user", "uuid": crate::state::new_id(), "message": {"role": "user", "content": message}});
    match crate::sessions::take_input(server, id, value, Value::Null) {
        Ok(()) => {
            if let Some(s) = server.sessions.get_mut(id) {
                let n = s.meta["resumed"]["n"].as_i64().unwrap_or(0) + 1;
                s.meta["resumed"] = json!({"n": n, "at": serde_json::Value::from(now())});
                let _ = s.save(&server.dir);
            }
            log(&format!("{id}: resumed after its usage limit reset"));
        }
        Err(e) => log(&format!("{id}: its resume not sent: {e}")),
    }
}

/// The watch: due looked at again when it says, or every 30 s.
pub(crate) fn watch(host: &Host) {
    let weak = std::sync::Arc::downgrade(host);
    tokio::spawn(async move {
        loop {
            if weak
                .upgrade()
                .is_none_or(|host| host.lock().unwrap().stopped)
            {
                return;
            }
            let (store_wait, enabled) = tokio::task::spawn_blocking(reenable)
                .await
                .unwrap_or((None, false));
            let wait = {
                let Some(host) = weak.upgrade() else { return };
                let mut server = host.lock().unwrap();
                if server.stopped {
                    return;
                }
                [due(&mut server, enabled), store_wait]
                    .into_iter()
                    .flatten()
                    .reduce(f64::min)
            };
            let wait = wait.map_or(30.0, |w| w.clamp(1.0, 30.0));
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resets_said_as_python_reads_them() {
        // (values from baudelib/hostresume.py's said_reset with the same now)
        let now = 1_765_000_000.0; // 2025-12-06T05:46:40Z
        assert_eq!(
            said_reset(
                "You've hit your 5-hour limit · resets 3:20pm (Europe/Dublin)",
                Some(now)
            ),
            Some(1765034400.0)
        );
        assert_eq!(
            said_reset("resets Dec 1, 9am (Europe/Dublin)", Some(now)),
            Some(1796115600.0)
        );
        assert_eq!(
            said_reset("resets 5am (UTC)", Some(now)),
            Some(1765083600.0)
        );
        assert_eq!(said_reset("resets 25 (UTC)", Some(now)), None);
        assert_eq!(said_reset("resets 3pm (Nowhere/Here)", Some(now)), None);
        assert_eq!(
            codex_reset(
                &json!({"primary": {"usedPercent": 100, "resetsAt": 1765000500}, "secondary": {"usedPercent": 20, "resetsAt": 1765900000}})
            ),
            Some(1765000500.0)
        );
    }
}
