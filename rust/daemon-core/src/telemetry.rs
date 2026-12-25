//! A host's telemetry: what the apps on its machine tell it (the telemetry op's
//! events, links, counts, line profiles, memory snapshots and errors), samples of its machine every SAMPLE_S while
//! it's on (or the machine alone every MACHINE_S), all read back by telemetry_read and switched by telemetry_set.
//! Kept in the host's state folder only: telemetry/<kind>/YYYY-MM-DD.jsonl (the day of each row's time, this
//! machine's: a row of the wire's type a line), telemetry/errors.json and telemetry/state.json.
//!
//! There's nothing in this process to line-profile by name, trace or snapshot,
//! so the host's row of profiling says its own picks, or what's named;
//! while line profiling's on, its own code is sampled instead (crate::ownwatch, with its panics, ops and lock times);
//! the apps (Baude's, Record's) send theirs, kept as they come.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, PoisonError, Weak},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Number;

use baude_wire::{Integer, types as wire};

use crate::filelines::FileLines;
use crate::machine::{self, round};
use crate::state::number;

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

// (the wire's enums of apps, as names: schema/types, checked against it by the tests)
const APPS: &[&str] = &["baude", "record", "phone", "emission"];
const PROCS: &[&str] = &["host", "baude", "record", "emission", "multiplex", "phone"];
const PROFILED: &[&str] = &["host", "baude", "record"];
const LINK_APPS: &[&str] = &["phone", "baude", "record"];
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
const TEXT_MAX: usize = 200;
const ERROR_TEXT_MAX: usize = 300;
const STACK_MAX: usize = 20;
const PENDING_MAX: usize = 500;
const CRUMBS_MAX: usize = 8;
const SENDERS_KEPT: usize = 5;
const NAME_MAX: usize = 200;
const COUNTS_MAX: usize = 2000;
const WITHIN_MAX: usize = 3;
const LINES_MAX: usize = 200;
const MEM_NAME_MAX: usize = 120;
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
const ALIASES: &[&str] = &["opus", "sonnet", "haiku", "fable"];

fn kept_days(kind: &str) -> i32 {
    KEEP_DAYS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(90, |(_, d)| *d)
}

// ---- what's told, as it's kept

/// A told number as f64 (0 if it isn't one f64 can hold).
fn f(n: &Number) -> f64 {
    n.as_f64().unwrap_or(0.0)
}

/// A told integer as i64 (0 if it's past i64).
fn n(i: &Integer) -> i64 {
    i.as_i64().unwrap_or(0)
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// s[-n:]
fn cut_end(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

/// One of the wire's enums as the name it has on the wire.
fn name_of<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v)
        .map(|s| s.trim_matches('"').to_owned())
        .unwrap_or_default()
}

/// A name as one of the wire's enums (each row type has its own enum of the apps it can be from).
fn as_enum<T: DeserializeOwned>(name: &str) -> Option<T> {
    T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(name)).ok()
}

/// The commit (its first 12 characters) and wire version of the code that made a row.
#[derive(Clone, Default)]
pub(crate) struct Ver {
    commit: Option<String>,
    wire: Option<Integer>,
}

impl Ver {
    fn of(commit: Option<Option<String>>, wire: Option<Option<Integer>>) -> Self {
        Ver {
            commit: commit
                .flatten()
                .filter(|c| !c.is_empty())
                .map(|c| cut(&c, 12)),
            wire: wire.flatten(),
        }
    }
}

/// A told text as it's kept: none if it's empty, else its first n characters.
fn kept_text(v: Option<Option<String>>, n: usize) -> Option<Option<String>> {
    v.flatten()
        .filter(|s| !s.is_empty())
        .map(|s| Some(cut(&s, n)))
}

/// A told text as it's kept where it's always there: null if it's empty, else its first n characters.
fn text_or_null(v: &Option<Option<String>>, n: usize) -> Option<Option<String>> {
    Some(kept_text(v.clone(), n).flatten())
}

/// A told number of seconds as it's kept: none if it's below 0, else rounded to places.
fn kept_seconds(v: Option<Option<Number>>, places: usize) -> Option<Option<Number>> {
    v.flatten()
        .and_then(|n| n.as_f64())
        .filter(|s| *s >= 0.0)
        .map(|s| Some(number(round(s, places))))
}

/// A told count as it's kept: none if it's below 0.
fn kept_count(v: Option<Option<Integer>>) -> Option<Option<Integer>> {
    v.flatten()
        .filter(|n| n.as_i64().is_some_and(|n| n >= 0))
        .map(Some)
}

fn rounded(n: &Number, places: usize) -> Number {
    number(round(f(n), places))
}

/// A told event as it's kept, or None (one with no host or session).
fn event_of(e: &wire::TelemetryEvent, app: &str, ver: &Ver) -> Option<wire::TelemetryEvent> {
    if e.host.is_empty() || e.session.is_empty() {
        return None;
    }
    Some(wire::TelemetryEvent {
        at: rounded(&e.at, 3),
        app: as_enum(app),
        kind: e.kind,
        host: cut(&e.host, TEXT_MAX),
        session: cut(&e.session, TEXT_MAX),
        seconds: kept_seconds(e.seconds.clone(), 3),
        turn: kept_text(e.turn.clone(), TEXT_MAX),
        model: kept_text(e.model.clone(), TEXT_MAX),
        effort: kept_text(e.effort.clone(), TEXT_MAX),
        tokens_input: kept_count(e.tokens_input.clone()),
        tokens_cache_write: kept_count(e.tokens_cache_write.clone()),
        tokens_cache_read: kept_count(e.tokens_cache_read.clone()),
        tokens_out: kept_count(e.tokens_out.clone()),
        tokens_in: kept_count(e.tokens_in.clone()),
        commit: Some(ver.commit.clone()),
        wire: Some(ver.wire.clone()),
        operator: None,
    })
}

/// A told link row as it's kept.
fn link_of(x: &wire::TelemetryLink, app: &str, ver: &Ver) -> wire::TelemetryLink {
    let app = if LINK_APPS.contains(&app) {
        app
    } else {
        "phone"
    };
    wire::TelemetryLink {
        at: rounded(&x.at, 3),
        app: as_enum(app),
        kind: x.kind,
        host: kept_text(x.host.clone(), TEXT_MAX),
        name: kept_text(x.name.clone(), TEXT_MAX),
        error: kept_text(x.error.clone(), TEXT_MAX),
        said: kept_text(x.said.clone(), TEXT_MAX),
        network: kept_text(x.network.clone(), TEXT_MAX),
        network_before: kept_text(x.network_before.clone(), TEXT_MAX),
        trace: kept_text(x.trace.clone(), TEXT_MAX),
        place: x
            .place
            .clone()
            .flatten()
            .filter(|p| LINK_PLACES.contains(&p.as_str()))
            .map(Some),
        reason: x
            .reason
            .clone()
            .flatten()
            .filter(|r| LINK_REASONS.contains(&r.as_str()))
            .map(Some),
        cause: x
            .cause
            .clone()
            .flatten()
            .filter(|c| LINK_CAUSES.contains(&c.as_str()))
            .map(Some),
        up_seconds: kept_seconds(x.up_seconds.clone(), 3),
        down_seconds: kept_seconds(x.down_seconds.clone(), 3),
        frozen_seconds: kept_seconds(x.frozen_seconds.clone(), 3),
        attempts: kept_count(x.attempts.clone()),
        screen: x.screen.flatten().map(Some),
        front: x.front.flatten().map(Some),
        idle: x.idle.flatten().map(Some),
        commit: Some(ver.commit.clone()),
        wire: Some(ver.wire.clone()),
    }
}

/// A told profile as it's kept, or None (one with no lines).
fn profile_of(p: &wire::TelemetryProfile, app: &str, ver: &Ver) -> Option<wire::TelemetryProfile> {
    let lines: Vec<wire::TelemetryLine> = p
        .lines
        .iter()
        .take(LINES_MAX)
        .map(|x| wire::TelemetryLine {
            file: cut(&x.file, TEXT_MAX),
            function: cut(&x.function, TEXT_MAX),
            code: Some(x.code.clone().flatten().map(|c| cut(&c, TEXT_MAX))),
            ..x.clone()
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    let picked = p
        .picked
        .iter()
        .flatten()
        .take(CANDIDATES)
        .map(|x| wire::TelemetryPick {
            function: cut(&x.function, 400),
            from: x.from.clone().filter(|_| x.to.is_some()),
            to: x.to.clone().filter(|_| x.from.is_some()),
            within: x.within.clone().map(|w| wire::TelemetryPickWithin {
                name: cut(&w.name, 400),
                ..w
            }),
            ..x.clone()
        })
        .collect();
    Some(wire::TelemetryProfile {
        at: p.at.clone(),
        from: p.from.clone(),
        app: as_enum(app)?,
        lines,
        picked: Some(picked),
        commit: Some(ver.commit.clone()),
        wire: Some(ver.wire.clone()),
    })
}

/// A told row of counts as it's kept, or None (one with none).
fn counters_of(
    row: &wire::TelemetryCounters,
    app: &str,
    ver: &Ver,
) -> Option<wire::TelemetryCounters> {
    let counts: Vec<wire::TelemetryCount> = row
        .counts
        .iter()
        .take(COUNTS_MAX)
        .filter(|c| !c.name.is_empty() && c.count.as_i64().is_some_and(|n| n >= 0))
        .map(|c| {
            let mut name = cut(&c.name, NAME_MAX);
            let named = matches!(
                c.kind,
                wire::TelemetryCountKind::Part | wire::TelemetryCountKind::Menu
            );
            if named && let Some((entity, key)) = name.split_once("|copy:") {
                name = match crate::uiindex::part_by_copy(entity, key) {
                    Some(part) => format!("{entity}/{part}"),
                    None => format!("{entity}/({key})"),
                };
            }
            let function = c.kind == wire::TelemetryCountKind::Function;
            wire::TelemetryCount {
                app: None,
                kind: c.kind,
                name,
                count: c.count.clone(),
                seconds: rounded(&c.seconds, 6),
                max: Some(c.max.clone().flatten().map(|m| rounded(&m, 6))),
                own: c
                    .own
                    .as_ref()
                    .filter(|_| function)
                    .map(|o| number(round(f(o).max(0.0), 6))),
                within: c.own.as_ref().filter(|_| function).map(|_| {
                    c.within
                        .iter()
                        .flatten()
                        .take(WITHIN_MAX)
                        .map(|w| wire::TelemetryCountWithinItem {
                            kind: w.kind,
                            name: cut(&w.name, NAME_MAX),
                            seconds: rounded(&w.seconds, 6),
                        })
                        .collect()
                }),
                failures: c
                    .failures
                    .clone()
                    .filter(|_| c.kind == wire::TelemetryCountKind::Subprocess),
            }
        })
        .collect();
    if counts.is_empty() {
        return None;
    }
    Some(wire::TelemetryCounters {
        at: rounded(&row.at, 3),
        from: rounded(&row.from, 3),
        app: as_enum(app)?,
        counts,
        commit: Some(ver.commit.clone()),
        wire: Some(ver.wire.clone()),
        span: row.span.clone(),
    })
}

/// A told memory snapshot as it's kept.
fn memory_of(r: &wire::TelemetryMemory, app: &str, ver: &Ver) -> Option<wire::TelemetryMemory> {
    Some(wire::TelemetryMemory {
        at: rounded(&r.at, 3),
        app: as_enum(app)?,
        pid: r.pid.clone(),
        took: kept_seconds(r.took.clone(), 4),
        objects: r.objects.clone(),
        trim: r.trim.clone(),
        totals: Some(
            r.totals
                .iter()
                .flatten()
                .take(40)
                .map(|t| wire::TelemetryTotal {
                    name: cut(&t.name, MEM_NAME_MAX),
                    ..t.clone()
                })
                .collect(),
        ),
        held: Some(
            r.held
                .iter()
                .flatten()
                .take(MEM_TOP * 2 + MEM_GROWERS)
                .map(|h| wire::TelemetryHeld {
                    name: cut(&h.name, MEM_NAME_MAX),
                    ..h.clone()
                })
                .collect(),
        ),
        sites: r.sites.as_ref().map(|sites| {
            sites
                .iter()
                .take(MEM_SITES)
                .map(|x| wire::TelemetrySite {
                    r#where: cut_end(&x.r#where, MEM_NAME_MAX),
                    ..x.clone()
                })
                .collect()
        }),
        commit: Some(ver.commit.clone()),
        wire: Some(ver.wire.clone()),
        span: r.span.clone(),
    })
}

fn crumb_of(c: &wire::TelemetryCrumb) -> wire::TelemetryCrumb {
    wire::TelemetryCrumb {
        at: rounded(&c.at, 3),
        action: c.action,
        screen: text_or_null(&c.screen, TEXT_MAX),
        part: text_or_null(&c.part, TEXT_MAX),
        widget: text_or_null(&c.widget, TEXT_MAX),
    }
}

/// Whether it's a trace id: lowercase hex of a trace's (32) or a span's (16) length, not all zeros.
fn is_trace_id(s: &str, span: bool) -> bool {
    let n = if span { 16 } else { 32 };
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && s.bytes().any(|b| b != b'0')
}

/// Who sent a trace, as it's kept: its app ("?" if it hasn't one), host, pid and commit.
fn from_of(f: Option<&wire::TraceFrom>) -> wire::TraceFrom {
    let f = f.cloned().unwrap_or_default();
    wire::TraceFrom {
        app: if f.app.is_empty() {
            "?".into()
        } else {
            cut(&f.app, TEXT_MAX)
        },
        host: text_or_null(&f.host, TEXT_MAX),
        pid: Some(f.pid.flatten()),
        commit: text_or_null(&f.commit, 12),
        additional: Default::default(),
    }
}

/// A told error's trace as it's kept, or None (one whose ids aren't ids).
fn trace_of(t: &wire::Trace) -> Option<wire::Trace> {
    if !is_trace_id(&t.id, false) || !is_trace_id(&t.span, true) {
        return None;
    }
    Some(wire::Trace {
        id: t.id.clone(),
        span: t.span.clone(),
        parent: Some(t.parent.clone().flatten().filter(|p| is_trace_id(p, true))),
        from: Some(from_of(t.from.as_ref())),
        additional: Default::default(),
    })
}

/// A sender as who sent it (from_of's) and its trace, count and last time.
fn sender(
    from: wire::TraceFrom,
    trace: Option<String>,
    count: Integer,
    last: Number,
) -> wire::TelemetrySender {
    wire::TelemetrySender {
        app: from.app,
        host: from.host,
        pid: from.pid,
        commit: from.commit,
        trace: Some(trace),
        count,
        last,
    }
}

fn senders_of(rows: &[wire::TelemetrySender]) -> Vec<wire::TelemetrySender> {
    let told: Vec<wire::TelemetrySender> = rows
        .iter()
        .take(50)
        .filter(|s| n(&s.count) > 0)
        .map(|s| {
            let from = from_of(Some(&wire::TraceFrom {
                app: s.app.clone(),
                host: s.host.clone(),
                pid: s.pid.clone(),
                commit: s.commit.clone(),
                additional: Default::default(),
            }));
            let trace = s.trace.clone().flatten().filter(|t| is_trace_id(t, false));
            sender(from, trace, s.count.clone(), rounded(&s.last, 3))
        })
        .collect();
    merge_senders(&[], &told)
}

/// Two lists of senders as one: each sender's counts added, its latest pid and trace, the latest SENDERS_KEPT.
fn merge_senders(
    old: &[wire::TelemetrySender],
    new: &[wire::TelemetrySender],
) -> Vec<wire::TelemetrySender> {
    type Key = (String, Option<String>, Option<String>);
    let key = |s: &wire::TelemetrySender| -> Key {
        (
            s.app.clone(),
            s.host.clone().flatten(),
            s.commit.clone().flatten(),
        )
    };
    let mut out: Vec<(Key, wire::TelemetrySender)> = Vec::new();
    for s in new.iter().rev().chain(old) {
        let k = key(s);
        match out.iter_mut().find(|(got, _)| *got == k) {
            None => out.push((k, s.clone())),
            Some((_, got)) => {
                if f(&s.last) > f(&got.last) {
                    got.pid = s.pid.clone();
                    got.trace = s.trace.clone();
                    got.last = s.last.clone();
                }
                got.count = (n(&got.count) + n(&s.count)).into();
            }
        }
    }
    let mut out: Vec<wire::TelemetrySender> = out.into_iter().map(|(_, s)| s).collect();
    out.sort_by(|a, b| f(&b.last).total_cmp(&f(&a.last)));
    out.truncate(SENDERS_KEPT);
    out
}

/// A told error as it's kept, or None (one without a fingerprint, type or count).
fn error_of(
    e: &wire::TelemetryError,
    app: &str,
    ver: Option<&Ver>,
) -> Option<wire::TelemetryError> {
    if e.fingerprint.is_empty() || e.r#type.is_empty() || n(&e.count) < 1 {
        return None;
    }
    // (the host's own say which app they're of; an app's are its own)
    let app = if app == "host" { e.app } else { as_enum(app)? };
    let last = rounded(&e.last, 3);
    let stack: Vec<String> = e.stack.iter().flatten().map(|x| cut(x, TEXT_MAX)).collect();
    let stack = stack[stack.len().saturating_sub(STACK_MAX)..].to_vec();
    let crumbs = e.crumbs.as_deref().unwrap_or_default();
    let crumbs = crumbs[crumbs.len().saturating_sub(CRUMBS_MAX)..]
        .iter()
        .map(crumb_of)
        .collect();
    let told_trace = e.trace.clone().flatten();
    let trace = told_trace.as_ref().and_then(trace_of);
    let mut senders = senders_of(e.senders.as_deref().unwrap_or_default());
    if senders.is_empty()
        && app == wire::TelemetryErrorApp::Host
        && let Some(from) = told_trace.as_ref().and_then(|t| t.from.as_ref())
    {
        let id = trace.as_ref().map(|t| t.id.clone());
        senders.push(sender(
            from_of(Some(from)),
            id,
            e.count.clone(),
            last.clone(),
        ));
    }
    let mut out = wire::TelemetryError {
        app,
        kind: e.kind,
        fingerprint: cut(&e.fingerprint, TEXT_MAX),
        r#type: cut(&e.r#type, TEXT_MAX),
        message: cut(&e.message, ERROR_TEXT_MAX),
        file: text_or_null(&e.file, TEXT_MAX),
        line: Some(e.line.clone().flatten()),
        function: text_or_null(&e.function, TEXT_MAX),
        stack: Some(stack),
        count: e.count.clone(),
        first: rounded(&e.first, 3),
        last,
        commit: text_or_null(&e.commit, TEXT_MAX),
        wire: Some(e.wire.clone().flatten()),
        first_commit: text_or_null(&e.first_commit, TEXT_MAX),
        screen: text_or_null(&e.screen, TEXT_MAX),
        part: text_or_null(&e.part, TEXT_MAX),
        wire_op: text_or_null(&e.wire_op, TEXT_MAX),
        code: Some(e.code.clone().flatten()),
        trace: Some(trace),
        senders: Some(senders),
        crumbs: Some(crumbs),
    };
    if let Some(ver) = ver
        && out.commit.clone().flatten().is_none()
        && out.wire.clone().flatten().is_none()
    {
        out.commit = Some(ver.commit.clone());
        out.wire = Some(ver.wire.clone());
    }
    if out.first_commit.clone().flatten().is_none() {
        out.first_commit = out.commit.clone();
    }
    Some(out)
}

/// An error of this process's own (a panic, a crash, a refused op), as error_of takes it: count, first and last
/// are now's.
pub(crate) fn own_error(
    kind: wire::TelemetryErrorKind,
    r#type: &str,
    message: String,
    fingerprint: String,
) -> wire::TelemetryError {
    wire::TelemetryError {
        app: wire::TelemetryErrorApp::Host,
        kind,
        r#type: r#type.to_owned(),
        message,
        fingerprint,
        stack: Some(vec![]),
        ..Default::default()
    }
}

// ---- added up

/// A process, kind and name counts are added up by.
type CountKey = (String, wire::TelemetryCountKind, String);

#[derive(Default)]
struct Tally {
    count: i64,
    seconds: f64,
    max: f64,
    /// (own seconds, within each (kind, name): seconds), if it's a function's
    own: Option<(
        f64,
        Vec<((wire::TelemetryCountWithinItemKind, String), f64)>,
    )>,
    failures: Option<wire::TelemetryCountFailures>,
}

/// Rows of counts added up: by process, kind and name, the most times first; legacy added in.
pub(crate) fn counted(
    rows: &[wire::TelemetryCounters],
    legacy: &[(String, wire::TelemetryCountKind, String, i64, f64)],
) -> Vec<wire::TelemetryCount> {
    let mut out: Vec<(CountKey, Tally)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut slot = |key: CountKey, out: &mut Vec<(CountKey, Tally)>| -> usize {
        *index
            .entry(format!("{}\u{0}{:?}\u{0}{}", key.0, key.1, key.2))
            .or_insert_with(|| {
                out.push((key, Tally::default()));
                out.len() - 1
            })
    };
    let add = |a: &Option<Integer>, b: &Option<Integer>| match (a, b) {
        (None, None) => None,
        _ => Some(Integer::from(
            a.as_ref().map_or(0, n) + b.as_ref().map_or(0, n),
        )),
    };
    for r in rows {
        let app = name_of(&r.app);
        for c in &r.counts {
            let i = slot((app.clone(), c.kind, c.name.clone()), &mut out);
            let got = &mut out[i].1;
            got.count += n(&c.count);
            got.seconds += f(&c.seconds);
            got.max = got.max.max(c.max.clone().flatten().as_ref().map_or(0.0, f));
            if let Some(told) = &c.failures {
                let mine = got.failures.get_or_insert_with(Default::default);
                mine.nonzero = add(&mine.nonzero, &told.nonzero);
                mine.signal = add(&mine.signal, &told.signal);
                mine.timeout = add(&mine.timeout, &told.timeout);
                mine.unstarted = add(&mine.unstarted, &told.unstarted);
            }
            if let Some(own) = &c.own {
                let mine = got.own.get_or_insert_with(|| (0.0, Vec::new()));
                mine.0 += f(own);
                for w in c.within.iter().flatten() {
                    let wk = (w.kind, w.name.clone());
                    match mine.1.iter_mut().find(|(k, _)| *k == wk) {
                        Some((_, total)) => *total += f(&w.seconds),
                        None => mine.1.push((wk, f(&w.seconds))),
                    }
                }
            }
        }
    }
    for (app, kind, name, count, seconds) in legacy {
        let i = slot((app.clone(), *kind, name.clone()), &mut out);
        out[i].1.count += count;
        out[i].1.seconds += seconds;
    }
    let function = |k: &CountKey| k.1 == wire::TelemetryCountKind::Function;
    out.sort_by(|(ka, a), (kb, b)| {
        function(ka)
            .cmp(&function(kb))
            .then(b.count.cmp(&a.count))
            .then(b.seconds.total_cmp(&a.seconds))
            .then(ka.2.cmp(&kb.2))
    });
    out.into_iter()
        .map(|((app, kind, name), t)| {
            let (own, within) = match t.own {
                Some((own, mut within)) => {
                    // (the most first, WITHIN_MAX of them, those above 0)
                    within.sort_by(|a, b| b.1.total_cmp(&a.1));
                    within.truncate(WITHIN_MAX);
                    let within = within
                        .into_iter()
                        .filter(|(_, s)| *s > 0.0)
                        .map(|((kind, name), s)| wire::TelemetryCountWithinItem {
                            kind,
                            name,
                            seconds: number(round(s, 6)),
                        })
                        .collect();
                    (Some(number(round(own, 6))), Some(within))
                }
                None => (None, None),
            };
            wire::TelemetryCount {
                app: as_enum(&app),
                kind,
                name,
                count: t.count.into(),
                seconds: number(round(t.seconds, 6)),
                max: Some((t.max != 0.0).then(|| number(round(t.max, 6)))),
                own,
                within,
                failures: t.failures,
            }
        })
        .collect()
}

/// A kind of count as what a function's time was within (part, menu, op), or None.
fn within_kind(k: wire::TelemetryCountKind) -> Option<wire::TelemetryPickWithinKind> {
    match k {
        wire::TelemetryCountKind::Part => Some(wire::TelemetryPickWithinKind::Part),
        wire::TelemetryCountKind::Menu => Some(wire::TelemetryPickWithinKind::Menu),
        wire::TelemetryCountKind::Op => Some(wire::TelemetryPickWithinKind::Op),
        _ => None,
    }
}

fn pick_kind(k: wire::TelemetryCountWithinItemKind) -> wire::TelemetryPickWithinKind {
    match k {
        wire::TelemetryCountWithinItemKind::Part => wire::TelemetryPickWithinKind::Part,
        wire::TelemetryCountWithinItemKind::Menu => wire::TelemetryPickWithinKind::Menu,
        wire::TelemetryCountWithinItemKind::Op => wire::TelemetryPickWithinKind::Op,
    }
}

/// What app's process profiles now, PER of its candidates in turn by the ROTATE_S window now is in.
fn aim_picks(app: &str, counted: &[wire::TelemetryCount], now: f64) -> Vec<wire::TelemetryPick> {
    let ours = |name: &str| {
        let (_, qual) = name.split_once(':').unwrap_or((name, ""));
        qual.rsplit('.').next().unwrap_or("").starts_with("telemetry")
    };
    let of_app = |c: &wire::TelemetryCount| c.app.as_ref().is_some_and(|a| name_of(a) == app);
    let mut each: HashMap<(String, String), f64> = HashMap::new();
    for c in counted {
        if of_app(c)
            && let Some(kind) = within_kind(c.kind)
            && n(&c.count) != 0
        {
            each.insert(
                (name_of(&kind), c.name.clone()),
                f(&c.seconds) / n(&c.count) as f64,
            );
        }
    }
    let mut scored: Vec<(f64, wire::TelemetryPick)> = Vec::new();
    for c in counted {
        let name = c.name.as_str();
        if !of_app(c)
            || c.kind != wire::TelemetryCountKind::Function
            || !name.contains(':')
            || name.contains('<')
            || ours(name)
        {
            continue;
        }
        let own = c.own.as_ref().map_or(0.0, f);
        if own <= 0.0 {
            continue;
        }
        let (mut score, mut most, mut most_w): (f64, Option<wire::TelemetryPickWithin>, f64) =
            (own, None, 0.0);
        for w in c.within.iter().flatten() {
            let kind = pick_kind(w.kind);
            let wsecs = f(&w.seconds);
            let mean = *each.get(&(name_of(&kind), w.name.clone())).unwrap_or(&0.0);
            let weighted = wsecs * (mean / WEIGHT_S).min(WEIGHT_MAX);
            score += weighted;
            if most.is_none() || weighted > most_w {
                most = Some(wire::TelemetryPickWithin {
                    kind,
                    name: w.name.clone(),
                    seconds: number(wsecs),
                    each: number(round(mean, 6)),
                });
                most_w = weighted;
            }
        }
        let pick = wire::TelemetryPick {
            function: name.to_owned(),
            count: c.count.clone(),
            seconds: number(round(own, 6)),
            from: None,
            to: None,
            within: most,
        };
        scored.push((score, pick));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.function.cmp(&b.1.function)));
    let mut found: Vec<wire::TelemetryPick> = scored
        .into_iter()
        .take(CANDIDATES)
        .map(|(_, p)| p)
        .collect();
    found.sort_by(|a, b| a.function.cmp(&b.function));
    if found.is_empty() {
        return found;
    }
    let turns = found.len().div_ceil(PER);
    let turn = ((now / ROTATE_S).floor() as i64).rem_euclid(turns as i64) as usize;
    found.into_iter().skip(turn * PER).take(PER).collect()
}

/// The family a model name is of (opus, from opus, opus[1m] or claude-opus-5-5[1m]), or None.
fn family_of(model: &str) -> Option<&'static str> {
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

/// A model's tokens in a turn's result (its modelUsage's, by model).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ModelTokens {
    #[serde(default)]
    input_tokens: Option<f64>,
    #[serde(default)]
    cache_creation_input_tokens: Option<f64>,
    #[serde(default)]
    cache_read_input_tokens: Option<f64>,
    #[serde(default)]
    output_tokens: Option<f64>,
}

/// A turn's tokens as a result's usage has them.
#[derive(Deserialize, Default)]
struct UsageTokens {
    #[serde(default)]
    input_tokens: Option<f64>,
    #[serde(default)]
    cache_creation_input_tokens: Option<f64>,
    #[serde(default)]
    cache_read_input_tokens: Option<f64>,
    #[serde(default)]
    output_tokens: Option<f64>,
}

/// What telemetry reads of the result a turn ended with (claude's stream-json result message).
#[derive(Deserialize, Default)]
pub(crate) struct TurnResult {
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    duration_ms: Option<f64>,
    #[serde(default)]
    usage: Option<UsageTokens>,
    #[serde(default)]
    model_usage_since_last_result: Option<BTreeMap<String, ModelTokens>>,
    #[serde(default, rename = "modelUsage")]
    model_usage: Option<BTreeMap<String, ModelTokens>>,
}

/// A turn's result's tokens, each kind apart: input, cache write, cache read, output.
fn tokens_of(result: &TurnResult) -> [i64; 4] {
    let each: Vec<[Option<f64>; 4]> = match (&result.model_usage_since_last_result, &result.usage) {
        (Some(by), _) => by
            .values()
            .map(|m| {
                [
                    m.input_tokens,
                    m.cache_creation_input_tokens,
                    m.cache_read_input_tokens,
                    m.output_tokens,
                ]
            })
            .collect(),
        (None, Some(u)) => vec![[
            u.input_tokens,
            u.cache_creation_input_tokens,
            u.cache_read_input_tokens,
            u.output_tokens,
        ]],
        (None, None) => vec![],
    };
    let mut out = [0i64; 4];
    for part in each {
        for (o, t) in out.iter_mut().zip(part) {
            *o += t.map_or(0, |t| (t.trunc() as i64).max(0));
        }
    }
    out
}

/// The model a turn ran on, as one name for it: of those its result says it used, the one of the chat's model's
/// family that wrote the most (or of any, if none is), else the chat's model.
fn model_of(result: &TurnResult, model: Option<&str>) -> Option<String> {
    for by in [&result.model_usage_since_last_result, &result.model_usage]
        .into_iter()
        .flatten()
    {
        let used: Vec<(&String, &ModelTokens)> = by.iter().filter(|(k, _)| !k.is_empty()).collect();
        let fam = model.and_then(family_of);
        let same: Vec<&(&String, &ModelTokens)> = used
            .iter()
            .filter(|(k, _)| family_of(k).is_some() && family_of(k) == fam)
            .collect();
        let pool: Vec<&(&String, &ModelTokens)> = if same.is_empty() {
            used.iter().collect()
        } else {
            same
        };
        let out = |m: &ModelTokens| m.output_tokens.unwrap_or(0.0);
        // (max: the first of the most)
        let mut best: Option<&(&String, &ModelTokens)> = None;
        for kv in pool {
            if best.is_none_or(|b| out(kv.1) > out(b.1)) {
                best = Some(kv);
            }
        }
        if let Some(best) = best {
            return Some(best.0.clone());
        }
    }
    model.map(str::to_owned)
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

/// Turns and tokens added up (a TelemetryDay's or TelemetryModel's).
#[derive(Default, Clone, Copy)]
struct Turns {
    turns: i64,
    tokens: i64,
    input: i64,
    cache_write: i64,
    cache_read: i64,
    output: i64,
    input_with_cache: i64,
}

impl Turns {
    fn add(&mut self, e: &wire::TelemetryEvent) {
        self.turns += 1;
        let told = |v: &Option<Option<Integer>>| {
            v.clone()
                .flatten()
                .map_or(0, |n| n.as_i64().unwrap_or(0))
                .max(0)
        };
        for (to, v) in [
            (&mut self.input, &e.tokens_input),
            (&mut self.cache_write, &e.tokens_cache_write),
            (&mut self.cache_read, &e.tokens_cache_read),
            (&mut self.output, &e.tokens_out),
            (&mut self.input_with_cache, &e.tokens_in),
        ] {
            let n = told(v);
            *to += n;
            self.tokens += n;
        }
    }

    fn day(self, day: String) -> wire::TelemetryDay {
        wire::TelemetryDay {
            day,
            turns: self.turns.into(),
            tokens: self.tokens.into(),
            input: self.input.into(),
            cache_write: self.cache_write.into(),
            cache_read: self.cache_read.into(),
            output: self.output.into(),
            input_with_cache: self.input_with_cache.into(),
        }
    }

    fn model(self, model: String, effort: Option<String>) -> wire::TelemetryModel {
        wire::TelemetryModel {
            model,
            effort: Some(effort),
            turns: self.turns.into(),
            tokens: self.tokens.into(),
            input: self.input.into(),
            cache_write: self.cache_write.into(),
            cache_read: self.cache_read.into(),
            output: self.output.into(),
            input_with_cache: self.input_with_cache.into(),
        }
    }
}

/// How long before now a rate goes back.
const RATE_S: f64 = 3600.0;

/// A turn's tokens (its cache's reads left out) put to each minute of the last hour it took, evenly.
fn spread(rate: &mut BTreeMap<(i64, Option<String>), (f64, f64)>, who: Option<String>, e: &wire::TelemetryEvent, now: f64) {
    let ended = f(&e.at);
    if ended < now - RATE_S || ended > now {
        return;
    }
    let took = e.seconds.clone().flatten().map_or(0.0, |s| f(&s)).max(1.0);
    let began = ended - took;
    let mut t = Turns::default();
    t.add(e);
    let (tokens, output) = ((t.input + t.cache_write + t.output) as f64, t.output as f64);
    // (one that began before the hour did: only the part of it in the hour)
    let first = (began.max(now - RATE_S) / 60.0).floor() as i64;
    for minute in first..=(ended / 60.0).floor() as i64 {
        let (from, to) = (minute as f64 * 60.0, (minute + 1) as f64 * 60.0);
        let share = ((to.min(ended) - from.max(began)) / took).max(0.0);
        if share > 0.0 {
            let had = rate.entry((minute, who.clone())).or_default();
            had.0 += tokens * share;
            had.1 += output * share;
        }
    }
}

/// The hosts' own turn_ended events added up (TelemetryUsage).
pub(crate) fn usage(events: &[wire::TelemetryEvent], now: f64) -> wire::TelemetryUsage {
    // (each family's full model ids, as the turns that ran on them said, in time order)
    let mut sorted: Vec<&wire::TelemetryEvent> = events.iter().collect();
    sorted.sort_by(|a, b| f(&a.at).total_cmp(&f(&b.at)));
    let mut ids: HashMap<&str, Vec<(f64, String)>> = HashMap::new();
    for e in sorted {
        if let Some(m) = e
            .model
            .clone()
            .flatten()
            .filter(|m| m.starts_with("claude-"))
            && let Some(fam) = family_of(&m)
        {
            ids.entry(fam).or_default().push((f(&e.at), m));
        }
    }
    // (an alias, as the full id the next turn of its family ran on)
    let name = |m: String, at: f64| -> String {
        let Some(fam) = family_of(&m).filter(|_| !m.starts_with("claude-")) else {
            return m;
        };
        let later: Vec<&String> = ids
            .get(fam)
            .into_iter()
            .flatten()
            .filter(|(t, _)| *t >= at)
            .map(|(_, m)| m)
            .collect();
        let long = later.iter().find(|x| x.contains("[1m]"));
        match long {
            Some(l) if m.contains("[1m]") => (*l).clone(),
            _ => later.first().map_or(m, |s| (*s).clone()),
        }
    };
    let mut seen = HashSet::new();
    let mut days: BTreeMap<String, Turns> = BTreeMap::new();
    let mut operators: BTreeMap<Option<String>, BTreeMap<String, Turns>> = BTreeMap::new();
    let mut rate: BTreeMap<(i64, Option<String>), (f64, f64)> = BTreeMap::new();
    let (mut models, mut combos): (
        Vec<((String, Option<String>), Turns)>,
        Vec<((String, Option<String>), Turns)>,
    ) = (vec![], vec![]);
    let tally =
        |table: &mut Vec<((String, Option<String>), Turns)>, k: (String, Option<String>), e| {
            match table.iter_mut().find(|(key, _)| *key == k) {
                Some((_, t)) => t.add(e),
                None => {
                    let mut t = Turns::default();
                    t.add(e);
                    table.push((k, t));
                }
            }
        };
    for e in events {
        if e.kind != wire::TelemetryEventKind::TurnEnded
            || e.app != Some(wire::TelemetryEventApp::Host)
        {
            continue;
        }
        let at = f(&e.at);
        let turn = e
            .turn
            .clone()
            .flatten()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| (at.round_ties_even() as i64).to_string());
        if !seen.insert((e.host.clone(), e.session.clone(), turn)) {
            continue;
        }
        days.entry(day_of(at)).or_default().add(e);
        let who = e.operator.clone().flatten();
        operators.entry(who.clone()).or_default().entry(day_of(at)).or_default().add(e);
        spread(&mut rate, who, e, now);
        if let Some(model) = e.model.clone().flatten().filter(|m| !m.is_empty()) {
            let model = name(model, at);
            tally(&mut models, (model.clone(), None), e);
            tally(&mut combos, (model, e.effort.clone().flatten()), e);
        }
    }
    let ranked = |mut table: Vec<((String, Option<String>), Turns)>| -> Vec<wire::TelemetryModel> {
        // (the most turns, then tokens, first; then by model and effort, one with an effort before one without)
        table.sort_by(|(ka, a), (kb, b)| {
            b.turns
                .cmp(&a.turns)
                .then(b.tokens.cmp(&a.tokens))
                .then(ka.0.cmp(&kb.0))
                .then(ka.1.is_none().cmp(&kb.1.is_none()))
                .then(ka.1.cmp(&kb.1))
        });
        table.into_iter().map(|((m, e), t)| t.model(m, e)).collect()
    };
    let listed = |days: BTreeMap<String, Turns>| days.into_iter().map(|(day, t)| t.day(day)).collect();
    let mut operators: Vec<(Option<String>, BTreeMap<String, Turns>)> = operators.into_iter().collect();
    operators.sort_by_key(|(_, days)| std::cmp::Reverse(days.values().map(|t| t.tokens).sum::<i64>()));
    wire::TelemetryUsage {
        operators: Some(
            operators.into_iter().map(|(who, days)| wire::TelemetryOperator { operator: Some(who), days: listed(days) }).collect(),
        ),
        rate: Some(
            rate.into_iter()
                .map(|((minute, who), (tokens, output))| wire::TelemetryRate {
                    at: (minute * 60).into(),
                    operator: Some(who),
                    tokens: (tokens.round() as i64).into(),
                    output: Some((output.round() as i64).into()),
                })
                .collect(),
        ),
        days: listed(days),
        models: ranked(models),
        combos: ranked(combos),
    }
}
// ---- rolled up

fn mean(xs: impl Iterator<Item = f64>) -> Option<f64> {
    let xs: Vec<f64> = xs.collect();
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

fn bucket(at: &Number, span: i64) -> i64 {
    (f(at) / span as f64).floor() as i64
}

/// Rows grouped by key, in the order each key was first seen.
fn grouped<'a, T, K: PartialEq>(rows: &'a [T], key: impl Fn(&T) -> K) -> Vec<(K, Vec<&'a T>)> {
    let mut groups: Vec<(K, Vec<&T>)> = Vec::new();
    for r in rows {
        let k = key(r);
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, g)) => g.push(r),
            None => groups.push((k, vec![r])),
        }
    }
    groups
}

/// The version fields of a row, as rows are rolled up by them.
fn ver_key(
    commit: &Option<Option<String>>,
    wire: &Option<Option<Integer>>,
) -> (Option<String>, Option<i64>) {
    (
        commit.clone().flatten(),
        wire.clone().flatten().and_then(|w| w.as_i64()),
    )
}

/// Samples rolled up, a row each span seconds (and each version of the code in it).
fn roll_samples(rows: &[wire::TelemetrySample], span: i64) -> Vec<wire::TelemetrySample> {
    let mut groups = grouped(rows, |r| (bucket(&r.at, span), ver_key(&r.commit, &r.wire)));
    groups.sort_by_key(|((b, _), _)| *b);
    let level = |p: &str| match p {
        "normal" => Some(0),
        "warning" => Some(1),
        "critical" => Some(2),
        _ => None,
    };
    groups
        .into_iter()
        .map(|((bucket, _), these)| {
            let first = these[0];
            let loads: Vec<Vec<f64>> = these
                .iter()
                .filter_map(|r| r.load.clone().flatten())
                .filter(|l| l.len() == 3)
                .map(|l| l.iter().map(f).collect())
                .collect();
            let load = (!loads.is_empty()).then(|| {
                (0..3)
                    .map(|i| {
                        number(round(
                            loads.iter().map(|l| l[i]).sum::<f64>() / loads.len() as f64,
                            2,
                        ))
                    })
                    .collect()
            });
            let bytes = |field: fn(&wire::TelemetrySample) -> &Option<Option<Integer>>| {
                Some(
                    mean(
                        these
                            .iter()
                            .filter_map(|r| field(r).clone().flatten())
                            .map(|n| n.as_i64().unwrap_or(0) as f64),
                    )
                    .map(|m| Integer::from(m.trunc() as i64)),
                )
            };
            let mut worst: Option<String> = None;
            for p in these
                .iter()
                .filter_map(|r| r.memory_pressure.clone().flatten())
            {
                if level(&p).is_some() && worst.as_deref().is_none_or(|w| level(&p) > level(w)) {
                    worst = Some(p);
                }
            }
            let procs = grouped(
                &these
                    .iter()
                    .flat_map(|r| r.procs.iter().flatten().cloned())
                    .collect::<Vec<_>>(),
                |p| (p.app, n(&p.pid)),
            )
            .into_iter()
            .map(|((app, pid), ps)| wire::TelemetryProc {
                app,
                pid: pid.into(),
                cpu: Some(
                    mean(
                        ps.iter()
                            .filter_map(|p| p.cpu.clone().flatten())
                            .map(|c| f(&c)),
                    )
                    .map(|c| number(round(c, 1))),
                ),
                rss: Some(
                    mean(
                        ps.iter()
                            .filter_map(|p| p.rss.clone().flatten())
                            .map(|r| n(&r) as f64),
                    )
                    .map(|m| Integer::from(m.trunc() as i64)),
                ),
            })
            .collect::<Vec<_>>();
            wire::TelemetrySample {
                at: Number::from(bucket * span),
                span: Some(Some(Number::from(span))),
                commit: Some(first.commit.clone().flatten()),
                wire: Some(first.wire.clone().flatten()),
                load: Some(load),
                memory_total: bytes(|r| &r.memory_total),
                memory_used: bytes(|r| &r.memory_used),
                swap_total: bytes(|r| &r.swap_total),
                swap_used: bytes(|r| &r.swap_used),
                memory_stall: Some(
                    mean(
                        these
                            .iter()
                            .filter_map(|r| r.memory_stall.clone().flatten())
                            .map(|m| f(&m)),
                    )
                    .map(|m| number(round(m, 2))),
                ),
                memory_pressure: Some(worst),
                procs: (!procs.is_empty()).then_some(procs),
                ..Default::default()
            }
        })
        .collect()
}

/// Rows of counts rolled up, a row each span seconds a process (and each version of its code).
fn roll_counts(rows: &[wire::TelemetryCounters], span: i64) -> Vec<wire::TelemetryCounters> {
    let mut groups = grouped(rows, |r| {
        (bucket(&r.at, span), r.app, ver_key(&r.commit, &r.wire))
    });
    groups.sort_by_key(|((b, ..), _)| *b);
    groups
        .into_iter()
        .map(|(_, these)| {
            let first = these[0];
            let owned: Vec<wire::TelemetryCounters> = these.iter().map(|r| (*r).clone()).collect();
            let at = these
                .iter()
                .map(|r| &r.at)
                .max_by(|a, b| f(a).total_cmp(&f(b)))
                .unwrap_or(&first.at)
                .clone();
            let from = these
                .iter()
                .map(|r| &r.from)
                .min_by(|a, b| f(a).total_cmp(&f(b)))
                .unwrap_or(&first.from)
                .clone();
            wire::TelemetryCounters {
                at,
                from,
                span: Some(Some(Number::from(span))),
                app: first.app,
                commit: Some(first.commit.clone().flatten()),
                wire: Some(first.wire.clone().flatten()),
                counts: counted(&owned, &[])
                    .into_iter()
                    .map(|c| wire::TelemetryCount { app: None, ..c })
                    .collect(),
            }
        })
        .collect()
}

/// Items kept over rows in time order: each as the last row it's in had it, its changes added up.
trait Changes: Clone {
    fn key(&self) -> &str;
    fn changes(&mut self) -> [&mut Option<Option<Integer>>; 2];
}

impl Changes for wire::TelemetryHeld {
    fn key(&self) -> &str {
        &self.name
    }
    fn changes(&mut self) -> [&mut Option<Option<Integer>>; 2] {
        [&mut self.count_change, &mut self.bytes_change]
    }
}

impl Changes for wire::TelemetrySite {
    fn key(&self) -> &str {
        &self.r#where
    }
    fn changes(&mut self) -> [&mut Option<Option<Integer>>; 2] {
        [&mut self.count_change, &mut self.bytes_change]
    }
}

fn summed<T: Changes>(lists: &[&[T]]) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    for items in lists {
        for x in *items {
            let mut x = x.clone();
            if let Some(got) = out.iter_mut().find(|g| g.key() == x.key()) {
                for (was, now) in got.changes().into_iter().zip(x.changes()) {
                    if let Some(was) = was.clone().flatten().and_then(|w| w.as_i64()) {
                        let now_n = now.clone().flatten().and_then(|n| n.as_i64()).unwrap_or(0);
                        *now = Some(Some((was + now_n).into()));
                    }
                }
                *got = x;
            } else {
                out.push(x);
            }
        }
    }
    out
}

/// Snapshots rolled up, a row each span seconds a process (and each version of its code).
fn roll_memory(rows: &[wire::TelemetryMemory], span: i64) -> Vec<wire::TelemetryMemory> {
    let mut groups = grouped(rows, |r| {
        (
            bucket(&r.at, span),
            r.app,
            r.pid.clone().flatten().and_then(|p| p.as_i64()),
            ver_key(&r.commit, &r.wire),
        )
    });
    groups.sort_by(|(a, _), (b, _)| {
        a.0.cmp(&b.0)
            .then(name_of(&a.1).cmp(&name_of(&b.1)))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    groups
        .into_iter()
        .map(|((bucket, app, pid, _), mut these)| {
            these.sort_by(|a, b| f(&a.at).total_cmp(&f(&b.at)));
            let first = these[0];
            let last_row = these[these.len() - 1];
            let mut by: Vec<(String, Vec<f64>)> = Vec::new();
            for t in these.iter().flat_map(|r| r.totals.iter().flatten()) {
                match by.iter_mut().find(|(name, _)| *name == t.name) {
                    Some((_, bs)) => bs.push(n(&t.bytes) as f64),
                    None => by.push((t.name.clone(), vec![n(&t.bytes) as f64])),
                }
            }
            let last: Vec<&str> = last_row
                .held
                .iter()
                .flatten()
                .map(|h| h.name.as_str())
                .collect();
            let helds: Vec<&[wire::TelemetryHeld]> = these
                .iter()
                .map(|r| r.held.as_deref().unwrap_or_default())
                .collect();
            let held = summed(&helds)
                .into_iter()
                .filter(|h| {
                    last.contains(&h.name.as_str())
                        || h.count_change
                            .clone()
                            .flatten()
                            .is_some_and(|c| c.as_i64() != Some(0))
                })
                .collect();
            let sites = these.iter().any(|r| r.sites.is_some()).then(|| {
                let last: Vec<&str> = last_row
                    .sites
                    .iter()
                    .flatten()
                    .map(|x| x.r#where.as_str())
                    .collect();
                let sites: Vec<&[wire::TelemetrySite]> = these
                    .iter()
                    .map(|r| r.sites.as_deref().unwrap_or_default())
                    .collect();
                summed(&sites)
                    .into_iter()
                    .filter(|x| last.contains(&x.r#where.as_str()))
                    .collect()
            });
            wire::TelemetryMemory {
                at: Number::from(bucket * span),
                span: Some(Some(Number::from(span))),
                app,
                commit: Some(first.commit.clone().flatten()),
                wire: Some(first.wire.clone().flatten()),
                pid: pid.map(|p| Some(p.into())),
                objects: mean(
                    these
                        .iter()
                        .filter_map(|r| r.objects.clone().flatten())
                        .map(|o| n(&o) as f64),
                )
                .map(|m| Some((m.trunc() as i64).into())),
                took: mean(
                    these
                        .iter()
                        .filter_map(|r| r.took.clone().flatten())
                        .map(|t| f(&t)),
                )
                .map(|m| Some(number(round(m, 4)))),
                trim: these
                    .iter()
                    .filter_map(|r| r.trim.clone().flatten())
                    .max_by_key(|t| t.as_i64().unwrap_or(0))
                    .map(Some),
                totals: Some(
                    by.into_iter()
                        .map(|(name, bs)| wire::TelemetryTotal {
                            name,
                            bytes: ((bs.iter().sum::<f64>() / bs.len() as f64).trunc() as i64)
                                .into(),
                        })
                        .collect(),
                ),
                held: Some(held),
                sites,
            }
        })
        .collect()
}

// ---- day files

/// A kind of row kept in day files: its time.
trait Row: Serialize + DeserializeOwned {
    fn at(&self) -> f64;
}

/// A kind of row rolled up as it gets old: the seconds each one is of (0: one moment's).
trait Rolled: Row {
    fn span(&self) -> f64;
    fn roll(rows: &[Self], span: i64) -> Vec<Self>;
}

macro_rules! rows {
    ($($t:ty),*) => {$(
        impl Row for $t {
            fn at(&self) -> f64 {
                f(&self.at)
            }
        }
    )*};
}
rows!(
    wire::TelemetryEvent,
    wire::TelemetryLink,
    wire::TelemetrySample,
    wire::TelemetryProfile,
    wire::TelemetryCounters,
    wire::TelemetryMemory
);

macro_rules! rolled {
    ($($t:ty => $roll:ident),*) => {$(
        impl Rolled for $t {
            fn span(&self) -> f64 {
                self.span.clone().flatten().as_ref().map_or(0.0, f)
            }
            fn roll(rows: &[Self], span: i64) -> Vec<Self> {
                $roll(rows, span)
            }
        }
    )*};
}
rolled!(
    wire::TelemetrySample => roll_samples,
    wire::TelemetryCounters => roll_counts,
    wire::TelemetryMemory => roll_memory
);

/// Rows as a day file's lines.
fn lines_of<T: Row>(rows: &[T]) -> Vec<u8> {
    let mut out = Vec::new();
    for r in rows {
        if let Ok(line) = serde_json::to_vec(r) {
            out.extend(line);
            out.push(b'\n');
        }
    }
    out
}

/// How many rows are rolled up at a time: a day file's never held whole (BaudeInternal#646).
const ROLL_CHUNK: usize = 256;

/// A day file of samples, counts or snapshots rolled up to a row each span seconds, unless it is already: read and
/// rolled ROLL_CHUNK rows at a time into a file beside it, put in its place once it's whole. (A span's rows cut by
/// a chunk's end come out as two rows of it, which every reader adds up.)
fn roll_file<T: Rolled>(path: &Path, span: i64) -> std::io::Result<()> {
    let mut needed = false;
    each_row::<T>(path, f64::NEG_INFINITY, f64::INFINITY, |r| needed |= r.span() < span as f64);
    if !needed {
        return Ok(());
    }
    let rolling = path.with_extension("jsonl.rolling");
    let mut out = BufWriter::new(fs::File::create(&rolling)?);
    let mut chunk: Vec<T> = Vec::with_capacity(ROLL_CHUNK);
    let mut written: std::io::Result<()> = Ok(());
    let mut flush = |chunk: &mut Vec<T>, out: &mut BufWriter<fs::File>| {
        if written.is_ok() && !chunk.is_empty() {
            written = out.write_all(&lines_of(&T::roll(chunk, span)));
        }
        chunk.clear();
    };
    each_row::<T>(path, f64::NEG_INFINITY, f64::INFINITY, |r| {
        chunk.push(r);
        if chunk.len() >= ROLL_CHUNK {
            flush(&mut chunk, &mut out);
        }
    });
    flush(&mut chunk, &mut out);
    written?;
    out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    fs::rename(&rolling, path)
}

/// A row's time, all of a line that's read to see whether it's in the range asked.
#[derive(Deserialize)]
struct At {
    at: Option<f64>,
}

/// Each row of a day file whose time is from start to end, to each, read a line at a time: a file's never held
/// whole, and a row out of the range isn't read past its time (a day's counts were 150 MB, read whole into rows
/// for every look at the Telemetry page and every roll-up: the host grew to 5 GB, BaudeInternal#646).
fn each_row<T: Row>(path: &Path, start: f64, end: f64, mut each: impl FnMut(T)) {
    let Ok(mut lines) = FileLines::open(path, 0) else { return };
    while let Some(line) = lines.next() {
        if let Ok(At { at: Some(at) }) = serde_json::from_slice::<At>(line)
            && !(start <= at && at <= end)
        {
            continue;
        }
        if let Ok(row) = serde_json::from_slice::<T>(line)
            && start <= row.at()
            && row.at() <= end
        {
            each(row);
        }
    }
}

/// Counts from start to end, rolled up to an hour a row as they're read (ROLL_CHUNK rows at a time), for what
/// adds them up (counted): never every row of the days asked held at once.
fn counters_rolled(dir: &Path, start: f64, end: f64) -> Vec<wire::TelemetryCounters> {
    let mut out: Vec<wire::TelemetryCounters> = Vec::new();
    let mut chunk: Vec<wire::TelemetryCounters> = Vec::with_capacity(ROLL_CHUNK);
    let take = |chunk: &mut Vec<wire::TelemetryCounters>, out: &mut Vec<wire::TelemetryCounters>| {
        out.extend(roll_counts(chunk, 3600));
        chunk.clear();
        if out.len() > ROLL_CHUNK {
            *out = roll_counts(out, 3600);
        }
    };
    for path in day_paths(dir, "counters", start, end) {
        each_row::<wire::TelemetryCounters>(&path, start, end, |r| {
            chunk.push(r);
            if chunk.len() >= ROLL_CHUNK {
                take(&mut chunk, &mut out);
            }
        });
    }
    take(&mut chunk, &mut out);
    out
}

/// The day files of a kind from start's day to end's, as far back as it's kept.
fn day_paths(dir: &Path, kind: &str, start: f64, end: f64) -> Vec<PathBuf> {
    let mut day = local_date(start.max(0.0));
    let last = local_date(end);
    let keep = kept_days(kind);
    if (last - day).get_days() > keep {
        day = last.checked_sub(jiff::Span::new().days(keep)).unwrap_or(day);
    }
    let mut out = Vec::new();
    while day <= last {
        out.push(dir.join(kind).join(format!("{day}.jsonl")));
        let Ok(next) = day.tomorrow() else { break };
        day = next;
    }
    out
}

/// errors.json: the errors kept, the latest ERRORS_KEPT.
#[derive(Deserialize)]
struct ErrorsFile {
    #[serde(default)]
    errors: Vec<KeptError>,
}

/// One of errors.json's rows: an error, or one an older or newer app wrote that isn't one (passed over alone).
#[derive(Deserialize)]
#[serde(untagged)]
enum KeptError {
    Error(Box<wire::TelemetryError>),
    Other(serde::de::IgnoredAny),
}

#[derive(Serialize)]
struct ErrorsOut<'a> {
    errors: Vec<&'a wire::TelemetryError>,
}

/// state.json: telemetry's switches and the functions named to profile, by app.
#[derive(Serialize, Deserialize, Default)]
struct KeptState {
    #[serde(default)]
    on: Option<bool>,
    #[serde(default)]
    line_profiling: Option<bool>,
    #[serde(default)]
    named: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    trace_memory: Option<bool>,
    #[serde(default)]
    machine: Option<bool>,
}

/// One of Baude's telemetry/YYYY-MM-DD.jsonl rows, as it kept them before counts: seconds on each page, uses of each
/// menu item.
#[derive(Deserialize)]
struct LegacyRow {
    at: f64,
    app: String,
    #[serde(default)]
    seconds: BTreeMap<String, f64>,
    #[serde(default)]
    uses: BTreeMap<String, i64>,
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
    /// The functions named to profile, by app (PROFILED's).
    named: BTreeMap<String, Vec<String>>,
    errors: HashMap<String, Option<String>>,
    picked: Vec<(String, Vec<wire::TelemetryPick>)>,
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
    /// The errors kept, by app:fingerprint (read from errors.json the first time they're wanted).
    errs: Option<Vec<(String, wire::TelemetryError)>>,
    due: bool,
}

/// The host's op counts: kind, name -> (count, seconds, longest).
#[derive(Default)]
struct Counts {
    counts: Vec<((wire::TelemetryCountKind, String), (i64, f64, f64))>,
    since: f64,
}

pub(crate) struct Telemetry {
    dir: PathBuf,
    ver: Ver,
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
        let kept: KeptState = fs::read(dir.join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let on = kept.on != Some(false);
        let mut named = kept.named;
        named.retain(|a, _| PROFILED.contains(&a.as_str()));
        Arc::new_cyclic(|me| Self {
            ver: Ver::of(
                Some(commit.map(str::to_owned)),
                Some(Some(Integer::from(i64::from(
                    baude_wire::constants::VERSION,
                )))),
            ),
            inner: Mutex::new(Inner {
                on,
                profiling: kept.line_profiling == Some(true),
                tracing: kept.trace_memory == Some(true),
                machine: kept.machine.map_or(on, |m| m),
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
                    let was = machine::disk_bytes();
                    {
                        let mut inner = me.inner.lock().unwrap();
                        if let Some((r, w)) = was {
                            inner.disk_was = Some((crate::state::now(), r, w));
                        }
                    }
                    me.changed();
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
        if let Some(fs) = inner.named.get(app) {
            return fs.clone();
        }
        inner
            .picked
            .iter()
            .find(|(a, _)| a == app)
            .map(|(_, ps)| ps.iter().map(|p| p.function.clone()).collect())
            .unwrap_or_default()
    }

    /// As the wire's TelemetryState has it.
    pub(crate) fn state(&self) -> wire::TelemetryState {
        let inner = self.inner.lock().unwrap();
        Self::state_of(&inner)
    }

    fn state_of(inner: &Inner) -> wire::TelemetryState {
        let profiling: Vec<wire::TelemetryProfiling> = PROFILED
            .iter()
            .filter_map(|a| {
                let named = inner.named.contains_key(*a);
                let picked = if named {
                    vec![]
                } else {
                    inner
                        .picked
                        .iter()
                        .find(|(n, _)| n == a)
                        .map(|(_, p)| p.clone())
                        .unwrap_or_default()
                };
                let error = if *a == "host" {
                    None
                } else {
                    inner.errors.get(*a).cloned().flatten()
                };
                Some(wire::TelemetryProfiling {
                    app: as_enum(a)?,
                    functions: Self::functions(inner, a),
                    default: !named,
                    error: Some(error),
                    picked: Some(picked),
                })
            })
            .collect();
        wire::TelemetryState {
            on: inner.on,
            line_profiler: true,
            line_profiling: inner.profiling,
            trace_memory: Some(inner.tracing),
            profiling,
            machine: Some(inner.machine),
        }
    }

    /// The chats in front on this machine now (Info's front).
    pub(crate) fn front(&self, own: Option<&str>) -> Vec<wire::TelemetryFront> {
        let inner = self.inner.lock().unwrap();
        let mut set: Vec<&(String, String)> = inner.fronts.iter().map(|(_, f)| f).collect();
        set.sort();
        set.dedup();
        set.into_iter()
            .map(|(h, s)| wire::TelemetryFront {
                host: h.clone(),
                session: s.clone(),
                operator: Some(own.map(str::to_owned)),
            })
            .collect()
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
        let rows = counted(&counters_rolled(&self.dir, now - SINCE_S, now), &[]);
        let from = number(round(now - SINCE_S, 3));
        let to = number(round(now, 3));
        let picked: Vec<(String, Vec<wire::TelemetryPick>)> = PROFILED
            .iter()
            .map(|a| {
                let ps = aim_picks(a, &rows, now)
                    .into_iter()
                    .map(|p| wire::TelemetryPick {
                        from: Some(from.clone()),
                        to: Some(to.clone()),
                        ..p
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
    pub(crate) fn keep_profile(&self, row: wire::TelemetryProfile) {
        if let Some(p) = profile_of(&row, "host", &self.ver)
            && let Err(e) = self.write("profiles", &[p])
        {
            eprintln!("baude-server: telemetry: profile not written: {e}");
        }
    }

    /// Sampling and the host's counts stopped, its errors written (the host stopping).
    pub(crate) fn stop(&self) {
        self.inner.lock().unwrap().wake.set();
        self.flush_errors();
        self.flush_counts();
    }

    /// telemetry_set's: switched and kept, the state returned.
    pub(crate) fn set(&self, msg: &wire::TelemetrySet) -> std::io::Result<wire::TelemetryState> {
        let (rerun, aim) = {
            let mut inner = self.inner.lock().unwrap();
            let sampling = (inner.on, inner.machine);
            if let Some(on) = msg.on.flatten()
                && on != inner.on
            {
                inner.on = on;
                if !on {
                    inner.cpu.clear();
                    inner.fronts.clear();
                }
            }
            if let Some(m) = msg.machine {
                inner.machine = m;
            }
            let rerun = (inner.on, inner.machine) != sampling;
            let mut aim = false;
            if let Some(p) = msg.line_profiling.flatten() {
                inner.profiling = p;
                aim = p;
            }
            if let Some(t) = msg.trace_memory.flatten() {
                inner.tracing = t;
            }
            if let Some(app) = msg.app.flatten().map(|a| name_of(&a)) {
                if msg.default.flatten() == Some(true) {
                    inner.named.remove(&app);
                    inner.errors.remove(&app);
                } else if let Some(fs) = msg.functions.clone().flatten() {
                    let mut names: Vec<String> = Vec::new();
                    for f in fs.iter().map(|f| f.trim()).filter(|f| !f.is_empty()) {
                        if !names.iter().any(|n| n == f) {
                            names.push(f.to_owned());
                        }
                    }
                    inner.named.insert(app.clone(), names);
                    inner.errors.remove(&app);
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
            KeptState {
                on: Some(inner.on),
                line_profiling: Some(inner.profiling),
                named: inner.named.clone(),
                trace_memory: Some(inner.tracing),
                machine: Some(inner.machine),
            }
        };
        crate::state::mkdir(&self.dir)?;
        crate::state::write_atomic(&self.dir.join("state.json"), &serde_json::to_vec(&kept)?)?;
        self.changed();
        Ok(self.state())
    }

    /// An app's telling kept (while it's on): whether Info's telemetry or front changed.
    pub(crate) fn keep(&self, told: &wire::Telemetry) -> std::io::Result<bool> {
        let app = name_of(&told.app);
        let app = app.as_str();
        if !APPS.contains(&app) {
            return Ok(false);
        }
        let mut changed = false;
        let on = {
            let mut inner = self.inner.lock().unwrap();
            inner.told_at = Instant::now();
            inner.on
        };
        if let Some(pid) = told.pid.as_i64().filter(|p| *p > 0).filter(|_| on) {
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
            let error = told.profile_error.clone().flatten();
            let mut inner = self.inner.lock().unwrap();
            if inner.errors.get(app).and_then(|e| e.as_ref()) != error.as_ref() {
                inner.errors.insert(app.to_owned(), error);
                changed = true;
            }
        }
        if !on {
            return Ok(changed);
        }
        let ver = Ver::of(told.commit.clone(), told.wire.clone());
        let errors = told.errors.as_deref().unwrap_or_default();
        if !errors.is_empty() {
            self.keep_errors(errors, app, Some(&ver));
        }
        if !PROFILED.contains(&app) && app != "phone" {
            return Ok(changed);
        }
        let links: Vec<wire::TelemetryLink> = told
            .links
            .iter()
            .flatten()
            .take(EVENTS_MAX)
            .map(|x| link_of(x, app, &ver))
            .collect();
        if !links.is_empty() {
            self.write("links", &links)?;
        }
        let events: Vec<wire::TelemetryEvent> = told
            .events
            .iter()
            .flatten()
            .take(EVENTS_MAX)
            .filter_map(|x| event_of(x, app, &ver))
            .collect();
        if !events.is_empty() {
            self.write("events", &events)?;
            if let Some(pid) = told.pid.as_i64()
                && self.follow_front(pid as u32, &events)
            {
                changed = true;
            }
        }
        if let Some(c) = told
            .counters
            .clone()
            .flatten()
            .and_then(|c| counters_of(&c, app, &ver))
        {
            self.write("counters", &[c])?;
        }
        if PROFILED.contains(&app) {
            if let Some(p) = told
                .profile
                .clone()
                .flatten()
                .and_then(|p| profile_of(&p, app, &ver))
            {
                self.write("profiles", &[p])?;
            }
            if let Some(m) = told
                .memory
                .clone()
                .flatten()
                .and_then(|m| memory_of(&m, app, &ver))
            {
                self.write("memory", &[m])?;
            }
        }
        Ok(changed)
    }

    /// A turn of a session of this host's ended (its result, on the chat's model and effort): kept as the host's own
    /// turn_ended.
    pub(crate) fn turn(
        &self,
        host_id: &str,
        session_id: &str,
        result: &TurnResult,
        model: Option<&str>,
        effort: Option<&str>,
        began: Option<f64>,
        by: Option<String>,
    ) {
        if !self.inner.lock().unwrap().on {
            return;
        }
        let now = crate::state::now();
        let took = match began {
            Some(b) if b != 0.0 => Some(now - b),
            _ => result.duration_ms.map(|d| d / 1000.0),
        };
        let [input, cache_write, cache_read, out] = tokens_of(result);
        let e = wire::TelemetryEvent {
            at: number(now),
            kind: wire::TelemetryEventKind::TurnEnded,
            host: host_id.to_owned(),
            session: session_id.to_owned(),
            seconds: Some(took.map(number)),
            turn: Some(result.uuid.clone()),
            model: Some(model_of(result, model)),
            effort: Some(effort.map(str::to_owned)),
            tokens_input: Some(Some(input.into())),
            tokens_cache_write: Some(Some(cache_write.into())),
            tokens_cache_read: Some(Some(cache_read.into())),
            tokens_out: Some(Some(out.into())),
            ..Default::default()
        };
        // (whose turn it was is this host's to say: one an app tells has none)
        if let Some(e) = event_of(&e, "host", &self.ver) {
            let _ = self.write("events", &[wire::TelemetryEvent { operator: Some(by), ..e }]);
        }
    }

    fn follow_front(&self, pid: u32, events: &[wire::TelemetryEvent]) -> bool {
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
            let here = (e.host.clone(), e.session.clone());
            match e.kind {
                wire::TelemetryEventKind::ChatFront => {
                    match inner.fronts.iter_mut().find(|(p, _)| *p == pid) {
                        Some((_, f)) => *f = here,
                        None => inner.fronts.push((pid, here)),
                    }
                }
                wire::TelemetryEventKind::ChatLeft if get(&inner).as_ref() == Some(&here) => {
                    inner.fronts.retain(|(p, _)| *p != pid);
                }
                _ => {}
            }
        }
        get(&inner) != before
    }

    // ---- errors

    /// An error of the host's own (own_error's), kept as one happening now.
    pub(crate) fn note(&self, err: wire::TelemetryError) {
        if self.inner.lock().unwrap_or_else(PoisonError::into_inner).on {
            let now = number(crate::state::now());
            let e = wire::TelemetryError {
                count: 1.into(),
                first: now.clone(),
                last: now,
                ..err
            };
            self.keep_errors(&[e], "host", Some(&self.ver.clone()));
        }
    }

    fn read_errs(&self, errs: &mut Errs) {
        if errs.errs.is_none() {
            let kept: Vec<wire::TelemetryError> = fs::read(self.dir.join("errors.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<ErrorsFile>(&b).ok())
                .map(|k| {
                    k.errors
                        .into_iter()
                        .filter_map(|e| match e {
                            KeptError::Error(e) => Some(*e),
                            KeptError::Other(_) => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut out: Vec<(String, wire::TelemetryError)> = Vec::new();
            for e in kept {
                let key = format!("{}:{}", name_of(&e.app), e.fingerprint);
                match out.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, got)) => *got = e,
                    None => out.push((key, e)),
                }
            }
            errs.errs = Some(out);
        }
    }

    fn cap_errors(errs: &mut Vec<(String, wire::TelemetryError)>) {
        if errs.len() > ERRORS_KEPT {
            errs.sort_by(|a, b| f(&b.1.last).total_cmp(&f(&a.1.last)));
            errs.truncate(ERRORS_KEPT);
        }
    }

    fn keep_errors(&self, errors: &[wire::TelemetryError], app: &str, ver: Option<&Ver>) {
        let rows: Vec<wire::TelemetryError> = errors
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
                let key = format!("{}:{}", name_of(&r.app), r.fingerprint);
                let Some((_, got)) = errs.iter_mut().find(|(k, _)| *k == key) else {
                    errs.push((key, r));
                    continue;
                };
                let first = if f(&r.first) < f(&got.first) {
                    r.first.clone()
                } else {
                    got.first.clone()
                };
                let last = if f(&r.last) > f(&got.last) {
                    r.last.clone()
                } else {
                    got.last.clone()
                };
                let count = Integer::from(n(&got.count) + n(&r.count));
                let senders = r.senders.as_deref().unwrap_or_default();
                if !senders.is_empty() {
                    got.senders = Some(merge_senders(
                        got.senders.as_deref().unwrap_or_default(),
                        senders,
                    ));
                }
                if f(&r.last) >= f(&got.last) {
                    // (the latest's say what it is now: where, its stack, the code it's in)
                    let senders = got.senders.take();
                    *got = wire::TelemetryError {
                        app: got.app,
                        kind: got.kind,
                        fingerprint: std::mem::take(&mut got.fingerprint),
                        r#type: std::mem::take(&mut got.r#type),
                        first_commit: got.first_commit.take(),
                        senders,
                        ..r
                    };
                }
                got.first = first;
                got.last = last;
                got.count = count;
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
        errs.retain(|(_, e)| f(&e.last) >= old);
        Self::cap_errors(errs);
        let body = ErrorsOut {
            errors: errs.iter().map(|(_, e)| e).collect(),
        };
        let written = serde_json::to_vec(&body)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                crate::state::mkdir(&self.dir)?;
                crate::state::write_atomic(&self.dir.join("errors.json"), &bytes)
            });
        if let Err(e) = written {
            eprintln!(
                "baude-server: telemetry: errors not written: {}",
                crate::state::os_text(&e, None)
            );
        }
    }

    fn error_rows(&self, start: f64, end: f64) -> Vec<wire::TelemetryError> {
        let mut guard = self.errs.lock().unwrap();
        self.read_errs(&mut guard);
        let mut rows: Vec<wire::TelemetryError> = guard
            .errs
            .as_ref()
            .unwrap()
            .iter()
            .filter(|(_, e)| f(&e.last) >= start && f(&e.first) <= end)
            .map(|(_, e)| e.clone())
            .collect();
        drop(guard);
        rows.sort_by(|a, b| f(&b.last).total_cmp(&f(&a.last)));
        rows
    }

    // ---- counts

    /// An op of the host's counted (its seconds), kept as a row every minute.
    pub(crate) fn count(&self, kind: wire::TelemetryCountKind, name: &str, seconds: f64) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (kind, cut(name, NAME_MAX));
        let room = counts.counts.len() < COUNTS_MAX;
        match counts.counts.iter_mut().find(|(k, _)| *k == key) {
            Some((_, got)) => {
                got.0 += 1;
                got.1 += seconds;
                got.2 = got.2.max(seconds);
            }
            // (at most COUNTS_MAX names a minute: op names come from the peer)
            None if room => counts.counts.push((key, (1, seconds, seconds))),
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
        let row = wire::TelemetryCounters {
            at: number(round(now, 3)),
            from: number(round(since, 3)),
            app: wire::TelemetryCountersApp::Host,
            counts: counts
                .into_iter()
                .map(|((kind, name), (c, s, m))| wire::TelemetryCount {
                    kind,
                    name,
                    count: c.into(),
                    seconds: number(round(s, 6)),
                    max: Some(Some(number(round(m, 6)))),
                    ..Default::default()
                })
                .collect(),
            commit: Some(self.ver.commit.clone()),
            wire: Some(self.ver.wire.clone()),
            span: None,
        };
        let _ = self.write("counters", &[row]);
    }

    // ---- day files

    fn write<T: Row>(&self, kind: &str, rows: &[T]) -> std::io::Result<()> {
        let mut by_day: Vec<(String, Vec<u8>)> = Vec::new();
        for r in rows {
            let day = day_of(r.at());
            let line = lines_of(std::slice::from_ref(r));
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
            let mut file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&path)
                .map_err(|e| crate::state::os_error(e, &path))?;
            file.write_all(&bytes)?;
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
                } else if age > MINUTE_AFTER_DAYS {
                    // (a day's counts, a row a minute of every function counted, an hour a row once it's past:
                    // Baude's own were 150 MB a day, BaudeInternal#646)
                    3600
                } else {
                    0
                };
                if span == 0 {
                    continue;
                }
                let path = self.dir.join(kind).join(&name);
                let rolled = match kind {
                    "metrics" => roll_file::<wire::TelemetrySample>(&path, span),
                    "memory" => roll_file::<wire::TelemetryMemory>(&path, span),
                    _ => roll_file::<wire::TelemetryCounters>(&path, span),
                };
                if let Err(e) = rolled {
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

    fn disks(&self, now: f64, row: &mut wire::TelemetrySample) {
        machine::disk_space(row);
        row.disk_read = Some(None);
        row.disk_write = Some(None);
        if let Some((r, w)) = machine::disk_bytes() {
            let was = self.inner.lock().unwrap().disk_was.replace((now, r, w));
            if let Some((t, r0, w0)) = was
                && now - t > 0.0
                && now - t <= DISK_GAP_S
            {
                let rate = |a: u64, b: u64| {
                    Some(Some(Integer::from(
                        ((a as f64 - b as f64) / (now - t))
                            .round_ties_even()
                            .max(0.0) as i64,
                    )))
                };
                row.disk_read = rate(r, r0);
                row.disk_write = rate(w, w0);
            }
        }
    }

    /// One sample of the machine and (procs) its processes.
    fn sample(&self, procs: bool) -> wire::TelemetrySample {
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
                        Some(number(round((cpu_s - c).max(0.0) / (now - t) * 100.0, 1)))
                    }
                    _ => None,
                };
                if let Some(app) = as_enum(&app) {
                    procs_out.push(wire::TelemetryProc {
                        app,
                        pid: i64::from(pid).into(),
                        cpu: Some(cpu),
                        rss: Some(Some(Integer::from(rss as i64))),
                    });
                }
            }
        }
        let mut row = wire::TelemetrySample {
            at: number(round(now, 3)),
            load: Some(machine::load().map(|l| l.into_iter().map(number).collect())),
            procs: procs.then_some(procs_out),
            commit: Some(self.ver.commit.clone()),
            wire: Some(self.ver.wire.clone()),
            ..Default::default()
        };
        machine::memory(&mut row);
        self.disks(now, &mut row);
        machine::battery(&mut row);
        row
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

    /// The host process's own memory snapshot: its totals (none where the system can't say them).
    fn own_memory(&self) -> Option<wire::TelemetryMemory> {
        let began = Instant::now();
        let totals: Vec<wire::TelemetryTotal> = machine::own_memory()
            .into_iter()
            .map(|(name, bytes)| wire::TelemetryTotal {
                name: name.to_owned(),
                bytes: Integer::from(i64::try_from(bytes).unwrap_or(i64::MAX)),
                ..Default::default()
            })
            .collect();
        if totals.is_empty() {
            return None;
        }
        Some(wire::TelemetryMemory {
            at: serde_json::Number::from_f64((crate::state::now() * 1000.0).round() / 1000.0)?,
            app: wire::TelemetryMemoryApp::Host,
            pid: Some(Some(Integer::from(i64::from(std::process::id())))),
            took: Some(serde_json::Number::from_f64((began.elapsed().as_secs_f64() * 1e4).round() / 1e4)),
            totals: Some(totals),
            held: Some(Vec::new()),
            commit: Some(self.ver.commit.clone()),
            wire: Some(self.ver.wire.clone()),
            ..Default::default()
        })
    }

    fn sampling(&self, wake: &Wake, on: bool) {
        if !on {
            while !wake.is_set() {
                let _ = self.write("metrics", &[self.sample(false)]);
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
                // (the host's own memory snapshot, as its apps tell theirs: on the same 30 s, 2 min away)
                if let Some(snap) = self.own_memory()
                    && let Err(e) = self.write("memory", &[snap])
                {
                    eprintln!("baude-server: telemetry: {e}");
                }
            }
            if let Err(e) = self.write("metrics", &[self.sample(with_procs)]) {
                eprintln!(
                    "baude-server: telemetry: {}",
                    crate::state::os_text(&e, None)
                );
            }
        }
    }

    // ---- read back

    /// kind's rows from start to end, the earliest first, the latest limit of them.
    /// A kind's rows from start to end, the latest limit of them (all: 0), read a line at a time (each_row).
    fn rows<T: Row>(&self, kind: &str, start: f64, end: f64, limit: usize) -> Vec<T> {
        let mut out: VecDeque<T> = VecDeque::new();
        for path in day_paths(&self.dir, kind, start, end) {
            each_row::<T>(&path, start, end, |r| {
                out.push_back(r);
                if limit > 0 && out.len() > limit {
                    out.pop_front();
                }
            });
        }
        let mut out: Vec<T> = out.into();
        out.sort_by(|a, b| a.at().total_cmp(&b.at()));
        out
    }

    /// What Baude kept before counts, in telemetry/YYYY-MM-DD.jsonl: (app, kind, name, count, seconds) each.
    fn legacy(
        &self,
        start: f64,
        end: f64,
    ) -> Vec<(String, wire::TelemetryCountKind, String, i64, f64)> {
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
            for d in text
                .lines()
                .filter_map(|l| serde_json::from_str::<LegacyRow>(l).ok())
            {
                if !(start <= d.at && d.at <= end) || !APPS.contains(&d.app.as_str()) {
                    continue;
                }
                for (page, v) in &d.seconds {
                    out.push((
                        d.app.clone(),
                        wire::TelemetryCountKind::Screen,
                        cut(page, NAME_MAX),
                        0,
                        *v,
                    ));
                }
                for (item, v) in &d.uses {
                    out.push((
                        d.app.clone(),
                        wire::TelemetryCountKind::Menu,
                        cut(item, NAME_MAX),
                        *v,
                        0.0,
                    ));
                }
            }
        }
        out
    }

    /// telemetry_read's answer (but its req).
    pub(crate) fn read(
        &self,
        msg: &wire::TelemetryRead,
        host_id: &str,
        local_models: impl FnOnce() -> Vec<wire::TelemetryLocalModel>,
    ) -> wire::TelemetryReadReply {
        use wire::TelemetryReadReplyTruncatedItem as Cut;
        use wire::TelemetryReadWhatItem as What;
        let start = f(&msg.from);
        let end = msg
            .to
            .clone()
            .flatten()
            .map_or_else(crate::state::now, |t| f(&t));
        let limit = msg
            .limit
            .clone()
            .flatten()
            .and_then(|l| l.as_i64())
            .map_or(LIMIT, |l| l.clamp(1, 100_000) as usize);
        let what = msg.what.clone().unwrap_or_default();
        let mut cut_short = Vec::new();
        let asked = |w: What| what.contains(&w);
        let mut reply = wire::TelemetryReadReply {
            host: host_id.to_owned(),
            state: self.state(),
            ..Default::default()
        };
        reply.events = asked(What::Events).then(|| {
            latest(
                self.rows("events", start, end, limit + 1),
                limit,
                Cut::Events,
                &mut cut_short,
            )
        });
        reply.links = asked(What::Links).then(|| {
            latest(
                self.rows("links", start, end, limit + 1),
                limit,
                Cut::Links,
                &mut cut_short,
            )
        });
        reply.metrics = asked(What::Metrics).then(|| {
            latest(
                self.rows("metrics", start, end, limit + 1),
                limit,
                Cut::Metrics,
                &mut cut_short,
            )
        });
        reply.profiles = asked(What::Profiles).then(|| {
            latest(
                self.rows("profiles", start, end, limit + 1),
                limit,
                Cut::Profiles,
                &mut cut_short,
            )
        });
        reply.counters = asked(What::Counters).then(|| {
            latest(
                self.rows("counters", start, end, limit + 1),
                limit,
                Cut::Counters,
                &mut cut_short,
            )
        });
        reply.memory = asked(What::Memory).then(|| {
            latest(
                self.rows("memory", start, end, limit + 1),
                limit,
                Cut::Memory,
                &mut cut_short,
            )
        });
        if asked(What::Usage) {
            reply.usage = Some(Some(usage(&self.rows("events", start, end, 0), crate::state::now())));
        }
        reply.errors = asked(What::Errors).then(|| {
            first(
                self.error_rows(start, end),
                limit,
                Cut::Errors,
                &mut cut_short,
            )
        });
        if asked(What::LocalModels) {
            reply.local_models = Some(local_models());
        }
        reply.counted = asked(What::Counted).then(|| {
            let rows = counted(
                &counters_rolled(&self.dir, start, end),
                &self.legacy(start, end),
            );
            first(rows, limit, Cut::Counted, &mut cut_short)
        });
        if !cut_short.is_empty() {
            reply.truncated = Some(cut_short);
        }
        reply
    }
}

/// The latest limit of rows (the earliest first), kind said to be cut short if they're more.
fn latest<T>(
    mut rows: Vec<T>,
    limit: usize,
    kind: wire::TelemetryReadReplyTruncatedItem,
    cut_short: &mut Vec<wire::TelemetryReadReplyTruncatedItem>,
) -> Vec<T> {
    if rows.len() > limit {
        cut_short.push(kind);
        rows.drain(..rows.len() - limit);
    }
    rows
}

/// The first limit of rows (the latest or most first), kind said to be cut short if they're more.
fn first<T>(
    mut rows: Vec<T>,
    limit: usize,
    kind: wire::TelemetryReadReplyTruncatedItem,
    cut_short: &mut Vec<wire::TelemetryReadReplyTruncatedItem>,
) -> Vec<T> {
    if rows.len() > limit {
        cut_short.push(kind);
        rows.truncate(limit);
    }
    rows
}

/// os.makedirs(path, mode=0o700, exist_ok=True)
fn mkdirs(path: &Path) -> std::io::Result<()> {
    crate::platform::mkdir_mode(path, true, 0o700).map_err(|e| crate::state::os_error(e, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    // (a schema document is any JSON: only the enum it names is read)
    fn schema_enum(file: &str, path: &[&str]) -> Vec<String> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/types");
        let doc: Value =
            serde_json::from_str(&fs::read_to_string(dir.join(file)).unwrap()).unwrap();
        let mut v = &doc;
        for p in path {
            v = &v[*p];
        }
        v.as_array()
            .into_iter()
            .flatten()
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
            PROFILED,
            "TelemetryProfiling.json",
            &["properties", "app", "enum"],
        );
        check(
            LINK_APPS,
            "TelemetryLink.json",
            &["properties", "app", "enum"],
        );
    }

    fn event(at: f64, model: &str, turn: &str) -> wire::TelemetryEvent {
        serde_json::from_value(
            json!({"at": at, "app": "host", "kind": "turn_ended", "host": "h", "session": "s",
            "turn": turn, "model": model, "tokens_input": 10, "tokens_out": 5}),
        )
        .unwrap()
    }

    #[test]
    fn usage_adds_up_turns() {
        let got = usage(&[
            event(100.0, "opus", "a"),
            event(200.0, "claude-opus-5-5", "b"),
            event(300.0, "claude-opus-5-5", "b"),
        ], 400.0);
        assert_eq!(got.models[0].model, "claude-opus-5-5");
        assert_eq!(got.models[0].turns.as_i64(), Some(2));
        assert_eq!(got.models[0].tokens.as_i64(), Some(30));
        assert_eq!(
            got.days
                .iter()
                .map(|d| d.turns.as_i64().unwrap())
                .sum::<i64>(),
            2
        );
    }

    /// Each person's turns are theirs, the most tokens first; and what's used a minute is a turn's tokens over the time it
    /// took, only what fell in the last hour of it.
    #[test]
    fn usage_is_each_persons_and_by_the_minute() {
        let now = 100_000.0 * 60.0;
        let turn = |at: f64, who: Option<&str>, turn: &str, tokens: i64, seconds: f64| wire::TelemetryEvent {
            operator: Some(who.map(str::to_owned)),
            tokens_input: Some(Some(tokens.into())),
            tokens_out: Some(Some(0.into())),
            seconds: Some(Some(number(seconds))),
            ..event(at, "claude-opus-5-5", turn)
        };
        let got = usage(
            &[
                turn(now - 60.0, Some("ada"), "a", 600, 120.0),
                turn(now - 60.0, Some("sam"), "b", 1000, 60.0),
                turn(now - RATE_S, None, "c", 7200, 7200.0),
                turn(now - 2.0 * RATE_S, Some("ada"), "d", 100, 60.0),
            ],
            now,
        );
        let people: Vec<_> = got.operators.unwrap().into_iter().map(|o| o.operator.flatten()).collect();
        assert_eq!(people, [None, Some("sam".to_owned()), Some("ada".to_owned())]);
        let rate = got.rate.unwrap();
        let of = |who: Option<&str>| -> Vec<(i64, i64)> {
            let theirs = rate.iter().filter(|r| r.operator.clone().flatten().as_deref() == who);
            theirs.map(|r| ((r.at.as_i64().unwrap() - now as i64) / 60, r.tokens.as_i64().unwrap())).collect()
        };
        assert_eq!(of(Some("ada")), [(-3, 300), (-2, 300)]);
        assert_eq!(of(Some("sam")), [(-2, 1000)]);
        assert_eq!(of(None), [], "over as the hour began");
    }

    #[test]
    fn events_are_kept_rounded_with_their_version() {
        let ver = Ver::of(Some(Some("abcdef1234567890".into())), Some(Some(57.into())));
        let told: wire::TelemetryEvent = serde_json::from_value(
            json!({"at": 5, "kind": "chat_front", "host": "h", "session": "s", "seconds": 1.23456}),
        )
        .unwrap();
        let got = json!(event_of(&told, "baude", &ver).unwrap());
        assert_eq!(got["at"], 5.0);
        assert_eq!(got["app"], "baude");
        assert_eq!(got["commit"], "abcdef123456");
        assert_eq!(got["wire"], 57);
        assert_eq!(got["seconds"], 1.235);
        let no_session: wire::TelemetryEvent = serde_json::from_value(
            json!({"at": 5, "kind": "chat_front", "host": "h", "session": ""}),
        )
        .unwrap();
        assert!(event_of(&no_session, "baude", &ver).is_none());
    }

    #[test]
    fn families() {
        assert_eq!(family_of("claude-opus-5-5[1m]"), Some("opus"));
        assert_eq!(family_of("gpt-5"), None);
    }

    #[test]
    fn a_turns_model_and_tokens_are_its_results() {
        let result: TurnResult = serde_json::from_value(json!({
            "uuid": "u", "duration_ms": 1500,
            "usage": {"input_tokens": 1, "output_tokens": 1},
            "modelUsage": {"claude-haiku-4-5": {"outputTokens": 900}, "claude-opus-5-5": {"outputTokens": 10}},
            "model_usage_since_last_result": {"claude-opus-5-5": {"inputTokens": 3, "cacheReadInputTokens": 4,
                "outputTokens": 10}, "claude-haiku-4-5": {"inputTokens": 2, "outputTokens": 900}}
        }))
        .unwrap();
        assert_eq!(tokens_of(&result), [5, 0, 4, 910]);
        assert_eq!(
            model_of(&result, Some("opus")).as_deref(),
            Some("claude-opus-5-5")
        );
        assert_eq!(
            model_of(&result, Some("gpt-5")).as_deref(),
            Some("claude-haiku-4-5")
        );
        assert_eq!(
            model_of(&TurnResult::default(), Some("opus")).as_deref(),
            Some("opus")
        );
    }

    #[test]
    fn errors_are_kept_and_added_up() {
        // (a time errors.json still keeps: it lets go of those older than they're kept)
        const T0: f64 = 1_900_000_000.0;
        let dir = tempfile::tempdir().unwrap();
        let t = Telemetry::new(dir.path(), Some("0123456789abcdef"));
        let told = |last: f64, message: &str| -> wire::TelemetryError {
            serde_json::from_value(json!({"app": "baude", "kind": "exception", "fingerprint": "f", "type": "KeyError",
                "message": message, "count": 2, "first": T0 + 1.0, "last": T0 + last, "stack": ["a", "b"],
                "trace": {"id": "0123456789abcdef0123456789abcdef", "span": "0123456789abcdef",
                          "from": {"app": "baude", "pid": 7}},
                "crumbs": [{"at": 1.23456, "action": "click", "screen": ""}]}))
            .unwrap()
        };
        t.keep_errors(&[told(10.0, "old")], "baude", Some(&Ver::default()));
        t.keep_errors(&[told(20.0, "new"), told(5.0, "older")], "baude", None);
        let rows = t.error_rows(0.0, T0 + 100.0);
        assert_eq!(rows.len(), 1);
        let e = &rows[0];
        assert_eq!(e.count.as_i64(), Some(6));
        assert_eq!(e.message, "new");
        assert_eq!(f(&e.last), T0 + 20.0);
        assert_eq!(f(&e.first), T0 + 1.0);
        assert_eq!(e.crumbs.as_ref().unwrap()[0].screen, Some(None));
        assert_eq!(f(&e.crumbs.as_ref().unwrap()[0].at), 1.235);
        assert_eq!(
            e.trace.clone().flatten().unwrap().from.unwrap().pid,
            Some(Some(7.into()))
        );
        t.flush_errors();
        let again = Telemetry::new(dir.path(), None);
        assert_eq!(again.error_rows(0.0, T0 + 100.0), rows);
    }

    #[test]
    fn counts_are_added_up_and_rolled() {
        let row = |at: f64, n: i64, own: f64| -> wire::TelemetryCounters {
            serde_json::from_value(json!({"at": at, "from": at - 60.0, "app": "baude", "counts": [
                {"kind": "op", "name": "send", "count": n, "seconds": 0.5, "max": 0.25},
                {"kind": "function", "name": "m:f", "count": 1, "seconds": 1.0, "own": own,
                 "within": [{"kind": "op", "name": "send", "seconds": own}]},
                {"kind": "subprocess", "name": "git", "count": 1, "seconds": 0.1, "failures": {"nonzero": 1}}]}))
            .unwrap()
        };
        let rows = [row(100.0, 2, 0.5), row(160.0, 3, 0.25)];
        let got = counted(
            &rows,
            &[(
                "baude".into(),
                wire::TelemetryCountKind::Menu,
                "x".into(),
                9,
                0.0,
            )],
        );
        let names: Vec<&str> = got.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["x", "send", "git", "m:f"]);
        assert_eq!(got[1].count.as_i64(), Some(5));
        assert_eq!(f(&got[1].seconds), 1.0);
        assert_eq!(
            got[2]
                .failures
                .as_ref()
                .unwrap()
                .nonzero
                .as_ref()
                .and_then(Integer::as_i64),
            Some(2)
        );
        assert_eq!(got[3].own.as_ref().map(f), Some(0.75));
        assert_eq!(f(&got[3].within.as_ref().unwrap()[0].seconds), 0.75);
        let rolled = roll_counts(&rows, 3600);
        assert_eq!(rolled.len(), 1);
        assert_eq!(f(&rolled[0].at), 160.0);
        assert_eq!(f(&rolled[0].from), 40.0);
        assert!(rolled[0].counts.iter().all(|c| c.app.is_none()));
        let picks = aim_picks("baude", &got, 0.0);
        assert_eq!(picks.len(), 1);
        assert_eq!(picks[0].within.as_ref().unwrap().name, "send");
    }

    #[test]
    fn samples_and_snapshots_are_rolled() {
        let sample = |at: f64, used: i64, pressure: &str| -> wire::TelemetrySample {
            serde_json::from_value(json!({"at": at, "load": [1.0, 2.0, 3.0], "memory_used": used,
                "memory_pressure": pressure, "procs": [{"app": "host", "pid": 1, "cpu": 10.0, "rss": 100}]}))
            .unwrap()
        };
        let got = roll_samples(
            &[sample(0.0, 10, "normal"), sample(30.0, 21, "warning")],
            60,
        );
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].memory_used, Some(Some(15.into())));
        assert_eq!(got[0].memory_pressure, Some(Some("warning".into())));
        assert_eq!(got[0].procs.as_ref().unwrap().len(), 1);
        let snap = |at: f64, change: i64| -> wire::TelemetryMemory {
            serde_json::from_value(json!({"at": at, "app": "baude", "pid": 3, "objects": 10,
                "totals": [{"name": "dict", "bytes": 100}],
                "held": [{"name": "dict", "count": 1, "count_change": change}]}))
            .unwrap()
        };
        let got = roll_memory(&[snap(0.0, 1), snap(10.0, 2)], 600);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].held.as_ref().unwrap()[0].count_change,
            Some(Some(3.into()))
        );
        assert_eq!(got[0].pid, Some(Some(3.into())));
        assert!(got[0].sites.is_none());
    }

    #[test]
    fn state_is_kept_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let t = Telemetry::new(dir.path(), None);
        let set: wire::TelemetrySet =
            serde_json::from_value(json!({"op": "telemetry_set", "on": false,
            "app": "baude", "functions": [" a ", "a", "b", ""]}))
            .unwrap();
        let state = t.set(&set).unwrap();
        assert!(!state.on);
        let again = Telemetry::new(dir.path(), None).state();
        assert!(!again.on);
        let baude = again
            .profiling
            .iter()
            .find(|p| p.app == wire::TelemetryProfilingApp::Baude)
            .unwrap();
        assert_eq!(baude.functions, ["a", "b"]);
        assert!(!baude.default);
    }
}
