//! The Kubernetes view's data (kubedata.py's part hostkube reaches): kubectl's answers as Freelens' pages and columns,
//! what a failure means (diagnose), a pod's containers and status, an object's references in its YAML, a custom
//! resource's printer columns (a JSONPath subset read here, no eval), and Home's totals of the stack's CPU and memory.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};

use baude_wire::types as wire;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{
    kubeconfig::{
        self as lk, KErr, kube_fmt_age, kube_get, kube_run, kube_run_opt, kube_seconds, loads,
    },
    py,
};
use crate::wording::say;

pub(crate) const KUBE_REFRESH_S: u64 = 10;
pub(crate) const KUBE_LOG_TAIL: i64 = 500;
const KUBE_RESTARTED_RECENTLY_S: f64 = 3600.0;

static NULL: Value = Value::Null;
static EMPTY: LazyLock<Value> = LazyLock::new(|| json!({}));

/// _km: an object's metadata ({} without).
pub(crate) fn km(o: &Value) -> &Value {
    match o.get("metadata") {
        Some(m) if py::truthy(m) => m,
        _ => &EMPTY,
    }
}

/// _ks: o's value at path, or None (missing, null, or not a mapping on the way).
pub(crate) fn ks<'a>(o: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut o = o;
    for k in path {
        o = o.as_object()?.get(*k)?;
        if o.is_null() {
            return None;
        }
    }
    Some(o)
}

/// o.get(k) (None for null too).
pub(crate) fn get<'a>(o: &'a Value, k: &str) -> Option<&'a Value> {
    o.as_object()?.get(k).filter(|v| !v.is_null())
}

/// a or b, as Python's.
fn or<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    match a {
        Some(v) if py::truthy(v) => Some(v),
        _ => b,
    }
}

fn s(v: Option<&Value>) -> String {
    v.map_or_else(|| "None".into(), py::str_of)
}

fn s_or(v: Option<&Value>, default: &str) -> String {
    v.map_or_else(|| default.into(), py::str_of)
}

fn list(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

// ---------------------------------------------------------------- what a failure means
static KLOG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[EWIF]\d{4} [\d:.]+\s+\d+ [\w.]+:\d+\] ").unwrap());

/// How a context signs in, from the kubeconfig alone (kube_signin).
#[derive(Default, Clone)]
pub(crate) struct Signin {
    pub context: Option<String>,
    pub command: Option<String>,
    pub profile: Option<String>,
}

pub(crate) struct Diagnosis {
    pub title: String,
    pub why: String,
    pub fix: Option<String>,
}

fn rx(p: &str) -> Regex {
    Regex::new(&format!("(?i){p}")).unwrap()
}

/// What a kubectl failure means, from all it wrote.
pub(crate) fn kube_diagnose(said: &str, signin: Option<&Signin>) -> Diagnosis {
    let mut lines: Vec<String> = Vec::new();
    for line in py::splitlines(said) {
        let line = py::strip(&KLOG.replace(line, "")).to_string();
        if !line.is_empty() && !lines.contains(&line) {
            lines.push(line);
        }
    }
    let text = lines.join("\n");
    let none = Signin::default();
    let signin = signin.unwrap_or(&none);
    let d = |title: String, why: String, fix: Option<String>| Diagnosis { title, why, fix };
    static PROFILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"The config profile \(([^)]+)\) could not be found").unwrap());
    if let Some(m) = PROFILE.captures(&text) {
        return d(
            say("kube.aws_profile_missing", &[("profile", json!(&m[1]))]),
            m[0].to_string(),
            Some(format!("aws configure sso --profile {}", &m[1])),
        );
    }
    let login = match &signin.profile {
        Some(p) if !p.is_empty() => format!("aws sso login --profile {p}"),
        _ => "aws sso login".to_string(),
    };
    let first = |pattern: &str, last: bool| -> Option<String> {
        let r = rx(pattern);
        let hits: Vec<String> = lines
            .iter()
            .filter(|l| r.is_match(l))
            .map(|l| {
                let l = l.strip_prefix("aws: [ERROR]: ").unwrap_or(l);
                l.strip_prefix("Unable to connect to the server: ")
                    .unwrap_or(l)
                    .to_string()
            })
            .collect();
        if last {
            hits.last().cloned()
        } else {
            hits.first().cloned()
        }
    };
    if let Some(why) = first(
        r"Token has expired and refresh failed|SSO session .*(expired|invalid)|Error loading SSO Token|UnauthorizedSSOTokenError|sso.*expired",
        false,
    ) {
        return d(say("kube.aws_expired", &[]), why, Some(login));
    }
    if let Some(why) = first(
        r"Unable to locate credentials|ExpiredToken|security token included in the request is (expired|invalid)",
        false,
    ) {
        return d(say("kube.aws_no_credentials", &[]), why, Some(login));
    }
    if let Some(why) = first(
        r"Reauthentication|gcloud auth login|problem refreshing your current auth tokens",
        false,
    ) {
        let why = why.rsplit(" (err: ").next().unwrap_or_default().to_string();
        return d(
            say("kube.gcloud_expired", &[]),
            why,
            Some("gcloud auth login".into()),
        );
    }
    if let Some(why) = first(r"AADSTS\d+|az login|kubelogin", false) {
        let why = why
            .find("AADSTS")
            .map_or(why.clone(), |i| why[i..].to_string());
        return d(say("kube.azure_expired", &[]), why, Some("az login".into()));
    }
    static NOT_FOUND: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"exec: executable (\S+) not found").unwrap());
    if let Some(m) = NOT_FOUND.captures(&text) {
        let path = std::env::var("PATH").unwrap_or_default();
        return d(
            say("kube.not_installed", &[("program", json!(&m[1]))]),
            say(
                "kube.not_on_path",
                &[("program", json!(&m[1])), ("path", json!(path))],
            ),
            None,
        );
    }
    if let Some(why) = first(
        r"cannot support interactive mode|standard input is not a terminal",
        false,
    ) {
        let fix = signin
            .context
            .as_ref()
            .filter(|c| !c.is_empty())
            .map(|c| format!("kubectl --context {c} get namespaces"));
        return d(say("kube.needs_terminal", &[]), why, fix);
    }
    if let Some(why) = first(
        r"must be logged in to the server|provide credentials|\(Unauthorized\)",
        true,
    ) {
        let fix = (signin.command.as_deref() == Some("aws")).then_some(login);
        return d(say("kube.credentials_refused", &[]), why, fix);
    }
    if let Some(why) = first(r"\(Forbidden\)|is forbidden:", true) {
        let why = why
            .strip_prefix("Error from server (Forbidden): ")
            .unwrap_or(&why)
            .to_string();
        return d(say("kube.not_allowed", &[]), why, None);
    }
    if let Some(why) = first(r"x509:|certificate", true) {
        return d(say("kube.untrusted_certificate", &[]), why, None);
    }
    if let Some(why) = first(r"was refused|connection refused", true) {
        static HERE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(127\.0\.0\.1|localhost|\[::1\]|host\.docker\.internal)[:/]").unwrap()
        });
        let title = if HERE.is_match(&why) {
            say("kube.not_running", &[])
        } else {
            say("kube.unreachable", &[])
        };
        return d(title, why, None);
    }
    if let Some(why) = first(
        r"no such host|i/o timeout|Unable to connect to the server|timed out|network is unreachable",
        true,
    ) {
        return d(say("kube.unreachable", &[]), why, None);
    }
    static PLUGIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"exec: executable (\S+) failed with exit code \d+").unwrap());
    if let Some(m) = PLUGIN.captures(&text) {
        let why = lines
            .iter()
            .find(|l| !l.contains("exec:"))
            .or(lines.last())
            .cloned()
            .unwrap_or_default();
        return d(
            say("kube.signin_failed", &[("program", json!(&m[1]))]),
            why,
            None,
        );
    }
    d(
        say("kube.kubectl_failed", &[]),
        lines.last().cloned().unwrap_or_default(),
        None,
    )
}

/// How a context signs in, from the kubeconfig alone (no cluster asked).
pub(crate) fn kube_signin(context: &str) -> Signin {
    let args: Vec<String> = [
        "config",
        "view",
        "--minify",
        "--context",
        context,
        "-o",
        "json",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let cfg = match kube_run("kubectl", &args, 10.0, None)
        .and_then(|t| loads(if t.is_empty() { "{}" } else { &t }))
    {
        Ok(cfg) => cfg,
        Err(_) => {
            return Signin {
                context: Some(context.into()),
                ..Default::default()
            };
        }
    };
    let users = get(&cfg, "users").filter(|u| py::truthy(u));
    let first = users.and_then(|u| u.get(0)).unwrap_or(&EMPTY);
    let user = or(get(first, "user"), None).unwrap_or(&EMPTY);
    let ex = or(get(user, "exec"), None).unwrap_or(&EMPTY);
    let args = list(get(ex, "args"));
    let mut env: HashMap<String, Value> = HashMap::new();
    for e in list(get(ex, "env")) {
        env.insert(
            s(get(e, "name")),
            get(e, "value").cloned().unwrap_or(Value::Null),
        );
    }
    let profile = match env.get("AWS_PROFILE").filter(|v| py::truthy(v)) {
        Some(v) => Some(py::str_of(v)),
        None => {
            let head = &args[..args.len().saturating_sub(1)];
            head.iter()
                .position(|a| a == "--profile")
                .map(|i| py::str_of(&args[i + 1]))
        }
    };
    let command = or(get(ex, "command"), None)
        .map(py::str_of)
        .unwrap_or_default();
    let base = command.rsplit('/').next().unwrap_or_default().to_string();
    Signin {
        context: Some(context.into()),
        command: Some(base).filter(|b| !b.is_empty()),
        profile,
    }
}

/// The resources the cluster serves, as kubectl names them.
pub(crate) fn kube_api_resources(context: &str) -> Result<Vec<String>, KErr> {
    let args: Vec<String> = ["--context", context, "api-resources", "-o", "name"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    Ok(kube_run("kubectl", &args, 30.0, None)?
        .split_whitespace()
        .map(str::to_owned)
        .collect())
}

/// Delete a pod, once it's confirmed: what to say of it.
pub(crate) fn kube_delete(
    context: &str,
    namespace: Option<&str>,
    name: Option<&str>,
    force: bool,
    server: Option<&str>,
) -> Result<String, KErr> {
    let target = lk::kube_target(context, server);
    let mut args: Vec<Option<&str>> = target.iter().map(|a| Some(a.as_str())).collect();
    args.extend([Some("delete"), Some("pod"), name, Some("-n"), namespace]);
    if force {
        args.extend([Some("--grace-period=0"), Some("--force")]);
    } else {
        args.push(Some("--wait=false"));
    }
    let shown = name.map_or(json!(null), |n| json!(n));
    match kube_run_opt("kubectl", &args, 60.0, None) {
        Ok(out) => {
            let out = py::strip(&out).to_string();
            Ok(if out.is_empty() {
                say("kube.deleted", &[("name", shown)])
            } else {
                out
            })
        }
        Err(e) if e.is_kube => Ok(say(
            "kube.delete_failed",
            &[("name", shown), ("why", json!(e.last))],
        )),
        Err(e) => Err(e),
    }
}

/// What a Secret shows: only its keys' names.
pub(crate) fn kube_secret_yaml(namespace: &str, name: &str, kind: &str, keys: &[String]) -> String {
    format!(
        "# Secret {namespace}/{name} ({kind})\n# {}\nkeys:\n{}",
        say("kube.secret_values_hidden", &[]),
        keys.iter()
            .map(|k| format!("  - {k}\n"))
            .collect::<String>()
    )
}

/// What an object is known by across a watch's events: its uid, or its namespace and name without one.
pub(crate) enum Uid {
    Uid(Value),
    Pair(String, String),
}

pub(crate) fn kube_uid(o: &Value) -> Uid {
    let m = km(o);
    match get(m, "uid").filter(|u| py::truthy(u)) {
        Some(u) => Uid::Uid(u.clone()),
        None => Uid::Pair(
            or(get(m, "namespace"), None)
                .map(py::str_of)
                .unwrap_or_default(),
            or(get(m, "name"), None).map(py::str_of).unwrap_or_default(),
        ),
    }
}

impl Uid {
    /// As a reply says it: "/".join(pair), or str(uid).
    pub(crate) fn text(&self) -> String {
        match self {
            Uid::Uid(u) => py::str_of(u),
            Uid::Pair(a, b) => format!("{a}/{b}"),
        }
    }
    /// A key for a map of them (the two kinds kept apart).
    pub(crate) fn key(&self) -> String {
        match self {
            Uid::Uid(u) => format!("u{}", py::repr(u)),
            Uid::Pair(a, b) => format!("p{a}\0{b}"),
        }
    }
}

// ---------------------------------------------------------------- quantities
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^([+-]?(?:\d+\.?\d*|\.\d+))(?:[eE]([+-]?\d+)|(Ki|Mi|Gi|Ti|Pi|Ei|n|u|m|k|M|G|T|P|E))?$",
    )
    .unwrap()
});

/// A quantity field of an object's (any kind's, free form) as a number (None if it isn't one).
pub(crate) fn kube_quantity(q: Option<&Value>) -> Option<f64> {
    let text = match q {
        Some(v) if py::truthy(v) => py::str_of(v),
        _ => String::new(),
    };
    quantity(&text)
}

/// A Kubernetes quantity ("250m", "64Mi", "2") as a number (None if it isn't one).
pub(crate) fn quantity(text: &str) -> Option<f64> {
    let m = QUANTITY.captures(py::strip(text))?;
    let n: f64 = m[1].parse().ok()?;
    if let Some(e) = m.get(2) {
        return Some(n * 10f64.powf(e.as_str().parse::<i64>().ok()? as f64));
    }
    let scale = match m.get(3).map(|x| x.as_str()) {
        Some("n") => 1e-9,
        Some("u") => 1e-6,
        Some("m") => 1e-3,
        Some("k") => 1e3,
        Some("M") => 1e6,
        Some("G") => 1e9,
        Some("T") => 1e12,
        Some("P") => 1e15,
        Some("E") => 1e18,
        Some("Ki") => 1024.0,
        Some("Mi") => 1024f64.powi(2),
        Some("Gi") => 1024f64.powi(3),
        Some("Ti") => 1024f64.powi(4),
        Some("Pi") => 1024f64.powi(5),
        Some("Ei") => 1024f64.powi(6),
        _ => 1.0,
    };
    Some(n * scale)
}

/// wording.format_bytes(n, "iec").
pub(crate) fn fmt_bytes(n: Option<f64>) -> String {
    let Some(n) = n else {
        return "N/A".into();
    };
    let mut v = n.max(0.0);
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut i = 0;
    while i < units.len() - 1 && v >= 1024.0 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0}{}", units[i])
    } else {
        format!("{v:.1}{}", units[i])
    }
}

// ---------------------------------------------------------------- pods
/// A pod's status as Freelens says it.
pub(crate) fn kube_pod_status(pod: &Value) -> String {
    let st = or(get(pod, "status"), None).unwrap_or(&EMPTY);
    let meta = or(get(pod, "metadata"), None).unwrap_or(&EMPTY);
    if get(st, "reason").and_then(Value::as_str) == Some("Evicted") {
        return "Evicted".into();
    }
    let containers = list(or(get(st, "containerStatuses"), None));
    if get(meta, "deletionTimestamp").is_some_and(py::truthy) {
        if containers.iter().any(|c| {
            or(get(c, "state"), None)
                .and_then(Value::as_object)
                .is_some_and(|s| s.contains_key("running") || s.contains_key("waiting"))
        }) {
            return "Terminating".into();
        }
        if get(meta, "finalizers").is_some_and(py::truthy) {
            return "Finalizing".into();
        }
    }
    let phase = get(st, "phase");
    if phase.is_none() || matches!(phase.and_then(Value::as_str), Some("Pending" | "Running")) {
        for c in list(or(get(st, "initContainerStatuses"), None))
            .iter()
            .chain(containers)
        {
            let state = or(get(c, "state"), None).unwrap_or(&EMPTY);
            let waiting = or(get(state, "waiting"), None).unwrap_or(&EMPTY);
            if let Some(r) = get(waiting, "reason").filter(|r| py::truthy(r))
                && r.as_str() != Some("PodInitializing")
            {
                return py::str_of(r);
            }
        }
    }
    or(phase, None).map_or_else(|| "Waiting".into(), py::str_of)
}

/// How a container's square looks, and that in words.
pub(crate) fn kube_container_look(cs: Option<&Value>, now: f64) -> (&'static str, String) {
    let Some(cs) = cs.filter(|c| py::truthy(c)) else {
        return ("starting", say("kube.not_started", &[]));
    };
    let state = or(get(cs, "state"), None).unwrap_or(&EMPTY);
    let restarts = or(get(cs, "restartCount"), None)
        .cloned()
        .unwrap_or(json!(0));
    let times = |look: String| {
        if py::truthy(&restarts) {
            say(
                "kube.with_restarts",
                &[("look", json!(look)), ("n", restarts.clone())],
            )
        } else {
            look
        }
    };
    let has = |k: &str| state.as_object().is_some_and(|s| s.contains_key(k));
    if has("running") {
        if !get(cs, "ready").is_some_and(py::truthy) {
            return ("starting", times(say("kube.running_not_ready", &[])));
        }
        let ended = kube_seconds(ks(cs, &["lastState", "terminated", "finishedAt"]), now);
        if let Some(ended) = ended.filter(|e| *e < KUBE_RESTARTED_RECENTLY_S) {
            return (
                "restarted",
                times(say(
                    "kube.running_restarted",
                    &[
                        ("ago", json!(kube_fmt_age(Some(ended)))),
                        ("at", json!(py::full_time(now - ended))),
                    ],
                )),
            );
        }
        return ("ok", times(say("kube.running_ready", &[])));
    }
    if has("terminated") {
        let t = &state["terminated"];
        let code = get(t, "exitCode");
        let reason = get(t, "reason");
        if !code.is_some_and(py::truthy)
            && (reason.is_none() || reason.and_then(Value::as_str) == Some("Completed"))
        {
            return ("done", say("kube.completed", &[]));
        }
        let reason = or(reason, None).map_or_else(|| "Error".into(), py::str_of);
        return (
            "bad",
            times(if code.is_some_and(py::truthy) {
                say(
                    "kube.terminated_code",
                    &[("reason", json!(reason)), ("code", code.cloned().unwrap())],
                )
            } else {
                say("kube.terminated", &[("reason", json!(reason))])
            }),
        );
    }
    let waiting = or(get(state, "waiting"), None).unwrap_or(&EMPTY);
    let reason = or(get(waiting, "reason"), None)
        .map(py::str_of)
        .unwrap_or_default();
    let bad = kube_status_tone(&reason) == Some("bad") || reason.starts_with("Invalid");
    (
        if bad { "bad" } else { "starting" },
        times(if reason.is_empty() {
            say("kube.waiting", &[])
        } else {
            say("kube.waiting_for", &[("reason", json!(reason))])
        }),
    )
}

/// A pod's containers, its init containers first: [(name, look, words, init)].
/// A pod's (free form, as kubectl gives it) containers: (name, look, words, whether it's an init container).
pub(crate) fn kube_containers(pod: &Value, now: f64) -> Vec<(String, &'static str, String, bool)> {
    let st = or(get(pod, "status"), None).unwrap_or(&EMPTY);
    let spec = or(get(pod, "spec"), None).unwrap_or(&EMPTY);
    let mut out = Vec::new();
    for (init, specs, statuses) in [
        (
            true,
            get(spec, "initContainers"),
            get(st, "initContainerStatuses"),
        ),
        (false, get(spec, "containers"), get(st, "containerStatuses")),
    ] {
        let statuses = list(or(statuses, None));
        let by = |name: &Value| {
            statuses
                .iter()
                .rev()
                .find(|c| c.get("name").unwrap_or(&NULL) == name)
        };
        let mut names: Vec<Value> = list(or(specs, None))
            .iter()
            .map(|c| c.get("name").cloned().unwrap_or(Value::Null))
            .collect();
        if names.is_empty() {
            for c in statuses {
                let n = c.get("name").cloned().unwrap_or(Value::Null);
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
        for name in names {
            let (look, words) = kube_container_look(by(&name), now);
            let name = if name.is_null() {
                String::new()
            } else {
                py::str_of(&name)
            };
            out.push((name, look, words, init));
        }
    }
    out
}

/// How a status reads: "ok", "warn" or "bad", or None.
pub(crate) fn kube_status_tone(text: &str) -> Option<&'static str> {
    let t = py::lower(text);
    let t = t.as_str();
    if matches!(
        t,
        "running"
            | "succeeded"
            | "active"
            | "bound"
            | "available"
            | "complete"
            | "ready"
            | "deployed"
            | "true"
            | "normal"
            | "superseded"
    ) {
        return Some("ok");
    }
    if matches!(
        t,
        "pending"
            | "terminating"
            | "finalizing"
            | "waiting"
            | "containercreating"
            | "released"
            | "suspended"
            | "pending-install"
            | "pending-upgrade"
            | "uninstalling"
    ) || t.starts_with("pending")
    {
        return Some("warn");
    }
    if matches!(
        t,
        "failed" | "evicted" | "error" | "notready" | "lost" | "warning" | "unknown"
    ) || t.contains("backoff")
        || t.contains("err")
        || t.contains("oom")
    {
        return Some("bad");
    }
    None
}

// ---------------------------------------------------------------- columns and pages
/// What a page's rows are made with: now, and the pods' or nodes' CPU and memory if it shows them.
#[derive(Clone)]
pub(crate) struct Mctx {
    pub now: f64,
    pub metrics: Option<Arc<PodMetrics>>,
    pub node_metrics: Option<Arc<NodeMetrics>>,
}

/// What a cell sorts by: its text (lowered) when the column has no key of its own, else that.
pub(crate) enum Key {
    Text,
    V(Value),
}

type Cell = Box<dyn Fn(&Value, &Mctx) -> Option<(Value, Key)> + Send + Sync>;

pub(crate) struct Column {
    pub title: String,
    pub kind: Option<&'static str>,
    /// A condition's tones (its status → ok, warn, bad); None: kube_status_tone.
    pub tone: Option<&'static [(&'static str, &'static str)]>,
    cell: Cell,
    k_age: bool,
}

type Col = Arc<Column>;

fn col(
    title: &str,
    kind: Option<&'static str>,
    cell: impl Fn(&Value, &Mctx) -> Option<(Value, Key)> + Send + Sync + 'static,
) -> Col {
    Arc::new(Column {
        title: title.into(),
        kind,
        tone: None,
        cell: Box::new(cell),
        k_age: false,
    })
}

/// A column whose key is its text.
fn tcol(
    title: &str,
    kind: Option<&'static str>,
    text: impl Fn(&Value, &Mctx) -> Option<Value> + Send + Sync + 'static,
) -> Col {
    col(title, kind, move |o, c| text(o, c).map(|t| (t, Key::Text)))
}

fn st(
    text: impl Fn(&Value) -> String + Send + Sync + 'static,
) -> impl Fn(&Value, &Mctx) -> Option<Value> {
    move |o, _| Some(Value::String(text(o)))
}

/// _ks(o, *path, default=d): the value itself (its str is the cell's text).
fn ksd(path: &'static [&'static str], d: &'static str) -> impl Fn(&Value, &Mctx) -> Option<Value> {
    move |o, _| Some(ks(o, path).cloned().unwrap_or_else(|| json!(d)))
}

/// o.get(k, d).
fn getd(k: &'static str, d: &'static str) -> impl Fn(&Value, &Mctx) -> Option<Value> {
    move |o, _| {
        Some(
            o.as_object()
                .and_then(|m| m.get(k))
                .cloned()
                .unwrap_or_else(|| json!(d)),
        )
    }
}

fn age_col(title: &str, path: &'static [&'static str]) -> Col {
    col(title, Some("age"), move |o, c| {
        let s = kube_seconds(ks(o, path), c.now);
        Some((
            json!(kube_fmt_age(s)),
            Key::V(s.map_or(Value::Null, py::float)),
        ))
    })
}

static K_NAME: LazyLock<Col> = LazyLock::new(|| {
    tcol("Name", Some("name"), |o, _| {
        Some(or(get(km(o), "name"), None).cloned().unwrap_or_else(|| {
            o.as_object()
                .and_then(|m| m.get("name"))
                .cloned()
                .unwrap_or(json!(""))
        }))
    })
});

static K_NS: LazyLock<Col> = LazyLock::new(|| {
    tcol("Namespace", Some("namespace"), |o, _| {
        Some(
            or(get(km(o), "namespace"), None)
                .cloned()
                .unwrap_or_else(|| {
                    o.as_object()
                        .and_then(|m| m.get("namespace"))
                        .cloned()
                        .unwrap_or(json!(""))
                }),
        )
    })
});

static K_AGE: LazyLock<Col> = LazyLock::new(|| {
    let c = age_col("Age", &["metadata", "creationTimestamp"]);
    Arc::new(Column {
        title: c.title.clone(),
        kind: c.kind,
        tone: None,
        cell: Box::new(move |o, x| (c.cell)(o, x)),
        k_age: true,
    })
});

fn ncol(title: &str, path: &'static [&'static str]) -> Col {
    col(title, None, move |o, _| {
        let v = ks(o, path);
        Some((
            json!(v.map(py::str_of).unwrap_or_default()),
            Key::V(v.cloned().unwrap_or(json!(-1))),
        ))
    })
}

fn status_col(title: &str, f: impl Fn(&Value) -> Value + Send + Sync + 'static) -> Col {
    tcol(title, Some("status"), move |o, _| Some(f(o)))
}

fn len_of(v: Option<&Value>) -> Option<usize> {
    match v {
        None => Some(0),
        Some(v) if !py::truthy(v) => Some(0),
        Some(Value::Array(a)) => Some(a.len()),
        Some(Value::Object(o)) => Some(o.len()),
        Some(Value::String(s)) => Some(s.chars().count()),
        _ => None,
    }
}

fn pod_ready(o: &Value) -> (usize, usize) {
    let cs = list(ks(o, &["status", "containerStatuses"]));
    let specs = list(ks(o, &["spec", "containers"]));
    let total = if specs.is_empty() {
        cs.len()
    } else {
        specs.len()
    };
    (
        cs.iter()
            .filter(|x| get(x, "ready").is_some_and(py::truthy))
            .count(),
        total,
    )
}

fn pod_usage(o: &Value, c: &Mctx, which: usize) -> Option<Option<f64>> {
    let m = c.metrics.as_ref()?;
    let key = (
        km(o)
            .get("namespace")
            .and_then(Value::as_str)
            .map(str::to_owned),
        km(o).get("name").and_then(Value::as_str).map(str::to_owned),
    );
    Some(m.get(&key).map(|u| if which == 0 { u.0 } else { u.1 }))
}

fn node_usage(o: &Value, c: &Mctx, which: usize) -> Option<Option<f64>> {
    let m = c.node_metrics.as_ref()?;
    let key = km(o).get("name").and_then(Value::as_str).map(str::to_owned);
    Some(m.get(&key).map(|u| if which == 0 { u.0 } else { u.1 }))
}

type Usage = fn(&Value, &Mctx, usize) -> Option<Option<f64>>;

fn cpu_col(f: Usage) -> Col {
    col("CPU", None, move |o, c| {
        let v = f(o, c, 0).flatten();
        Some(match v {
            None => (json!("N/A"), Key::V(json!(-1))),
            Some(v) => (json!(format!("{v:.3}")), Key::V(json!(v))),
        })
    })
}

fn mem_col(f: Usage) -> Col {
    col("Memory", None, move |o, c| {
        let v = f(o, c, 1).flatten();
        Some((
            json!(fmt_bytes(v)),
            Key::V(v.map_or(json!(-1), |v| json!(v))),
        ))
    })
}

static KUBE_REF_FIELDS: &[(&[&str], &str, &str)] = &[
    (&["metadata"], "namespace", "Namespace"),
    (&["ownerReferences"], "name", "*"),
    (&["scaleTargetRef"], "name", "*"),
    (&["roleRef"], "name", "*"),
    (&["subjects"], "name", "*"),
    (&["involvedObject"], "name", "*"),
    (&["regarding"], "name", "*"),
    (&["targetRef"], "name", "*"),
    (&["related"], "name", "*"),
    (&["spec"], "nodeName", "Node"),
    (&["spec"], "serviceAccountName", "ServiceAccount"),
    (&["spec"], "priorityClassName", "PriorityClass"),
    (&["spec"], "runtimeClassName", "RuntimeClass"),
    (&["spec"], "volumeName", "PersistentVolume"),
    (&["spec"], "storageClassName", "StorageClass"),
    (&["spec"], "ingressClassName", "IngressClass"),
    (&["spec"], "serviceName", "Service"),
    (&["configMap"], "name", "ConfigMap"),
    (&["configMapRef"], "name", "ConfigMap"),
    (&["configMapKeyRef"], "name", "ConfigMap"),
    (&["secret"], "secretName", "Secret"),
    (&["secret"], "name", "Secret"),
    (&["secretRef"], "name", "Secret"),
    (&["secretKeyRef"], "name", "Secret"),
    (&["imagePullSecrets"], "name", "Secret"),
    (&["tls"], "secretName", "Secret"),
    (
        &["persistentVolumeClaim"],
        "claimName",
        "PersistentVolumeClaim",
    ),
    (&["claimRef"], "name", "*"),
    (&["backend", "service"], "name", "Service"),
    (&["defaultBackend", "service"], "name", "Service"),
];

const KUBE_CLUSTER_KINDS: &[&str] = &[
    "Node",
    "Namespace",
    "PersistentVolume",
    "StorageClass",
    "PriorityClass",
    "RuntimeClass",
    "IngressClass",
    "ClusterRole",
    "ClusterRoleBinding",
    "CustomResourceDefinition",
];

/// A reference in an object's YAML: (line, column, length, (kind, name, namespace)), 0-based.
pub(crate) type Ref = (usize, usize, usize, (String, String, Option<String>));

struct Frame {
    indent: usize,
    path: Vec<String>,
    keys: Vec<(String, (usize, usize, String))>,
    last: Option<String>,
}

fn key_of<'a>(f: &'a Frame, k: &str) -> Option<&'a (usize, usize, String)> {
    f.keys.iter().find(|(x, _)| x == k).map(|(_, v)| v)
}

/// The names of other objects in an object's YAML as kubectl writes it, by KUBE_REF_FIELDS.
pub(crate) fn kube_yaml_refs(text: &str, namespace: Option<&str>) -> Vec<Ref> {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^([\w./-]+|"[^"]*"):(?: (.*))?$"#).unwrap());
    let mut out: Vec<Ref> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut skip: Option<usize> = None;
    let close = |f: Frame, out: &mut Vec<Ref>| {
        for (key, (line, col, value)) in &f.keys {
            let kind = KUBE_REF_FIELDS.iter().find(|(end, k_, _)| {
                *k_ == key.as_str() && {
                    let from = f.path.len().saturating_sub(end.len());
                    f.path[from..]
                        .iter()
                        .map(String::as_str)
                        .eq(end.iter().copied())
                }
            });
            let mut kind = kind.map(|(_, _, k)| k.to_string());
            if kind.as_deref() == Some("*") {
                kind = key_of(&f, "kind")
                    .map(|v| v.2.clone())
                    .filter(|k| !k.is_empty())
                    .or_else(|| {
                        (f.path.last().map(String::as_str) == Some("scaleTargetRef"))
                            .then(|| "Deployment".to_string())
                    });
            }
            let Some(kind) = kind.filter(|k| !k.is_empty() && k != "User" && k != "Group") else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            let ns = key_of(&f, "namespace")
                .map(|v| v.2.clone())
                .filter(|n| !n.is_empty())
                .or_else(|| {
                    if KUBE_CLUSTER_KINDS.contains(&kind.as_str()) || kind == "Namespace" {
                        None
                    } else {
                        namespace.map(str::to_owned)
                    }
                });
            out.push((
                *line,
                *col,
                value.chars().count(),
                (kind, value.clone(), ns),
            ));
        }
    };
    for (no, raw) in text.split('\n').enumerate() {
        let mut s = raw.trim_start_matches(' ');
        let mut n = raw.chars().count() - s.chars().count();
        if let Some(sk) = skip {
            if s.is_empty() || n > sk {
                continue;
            }
            skip = None;
        }
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        let mut dash = false;
        while s == "-" || s.starts_with("- ") {
            dash = true;
            n += 2;
            s = s.get(2..).unwrap_or("");
        }
        while frames
            .last()
            .is_some_and(|f| f.indent > n || dash && f.indent == n)
        {
            let f = frames.pop().unwrap();
            close(f, &mut out);
        }
        let Some(m) = KEY.captures(s) else { continue };
        if frames.last().is_none_or(|f| f.indent < n) {
            let path = match frames.last() {
                Some(up) => {
                    let mut p = up.path.clone();
                    p.push(up.last.clone().unwrap_or_default());
                    p
                }
                None => vec![],
            };
            frames.push(Frame {
                indent: n,
                path,
                keys: vec![],
                last: None,
            });
        }
        let key = m[1].trim_matches('"').to_string();
        let mut value = py::strip(m.get(2).map_or("", |x| x.as_str())).to_string();
        let lead = raw.chars().count() - s.chars().count();
        let mut col = lead
            + match m.get(2) {
                Some(g) => s[..g.start()].chars().count(),
                None => s.chars().count(),
            };
        let vc: Vec<char> = value.chars().collect();
        if vc.len() > 1 && vc[0] == vc[vc.len() - 1] && (vc[0] == '"' || vc[0] == '\'') {
            value = vc[1..vc.len() - 1].iter().collect();
            col += 1;
        }
        let f = frames.last_mut().unwrap();
        let entry = (no, col, value.clone());
        match f.keys.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = entry,
            None => f.keys.push((key.clone(), entry)),
        }
        f.last = Some(key);
        if !value.is_empty() {
            skip = Some(n);
        }
    }
    while let Some(f) = frames.pop() {
        close(f, &mut out);
    }
    out.sort_by(|a, b| {
        (a.0, a.1, a.2, &a.3.0, &a.3.1)
            .cmp(&(b.0, b.1, b.2, &b.3.0, &b.3.1))
            .then_with(|| a.3.2.cmp(&b.3.2))
    });
    out
}

/// The resource kubectl calls a kind by: Ingress → ingresses, NetworkPolicy → networkpolicies.
pub(crate) fn kube_resource(kind: &str) -> String {
    let k = kind.to_lowercase();
    if k.ends_with("endpoints") {
        k
    } else if k.ends_with('s') || k.ends_with('x') || k.ends_with("ch") || k.ends_with("sh") {
        k + "es"
    } else if k.ends_with('y')
        && !k.chars().rev().nth(1).is_some_and(|c| "aeiou".contains(c))
        && k.chars().count() > 1
    {
        format!("{}ies", &k[..k.len() - 1])
    } else if k == "y" {
        // ("y"[-2:-1] is "", which is in any string)
        "ys".into()
    } else {
        k + "s"
    }
}

pub(crate) fn kube_climb(kind: &str) -> Option<&'static str> {
    match kind {
        "ReplicaSet" => Some("replicasets"),
        "Job" => Some("jobs"),
        _ => None,
    }
}

/// The ownerReference that controls o (the first one, if none says it does), or None.
pub(crate) fn kube_controller(o: &Value) -> Option<&Value> {
    let refs = list(or(get(km(o), "ownerReferences"), None));
    refs.iter()
        .find(|r| get(r, "controller").is_some_and(py::truthy))
        .or(refs.first())
}

fn owner_text(o: &Value) -> String {
    kube_controller(o).map_or(String::new(), |r| {
        format!("{}/{}", s(get(r, "kind")), s(get(r, "name")))
    })
}

fn true_conditions(o: &Value) -> String {
    list(ks(o, &["status", "conditions"]))
        .iter()
        .filter(|x| get(x, "status").and_then(Value::as_str) == Some("True"))
        .map(|x| s_or(x.get("type"), ""))
        .collect::<Vec<_>>()
        .join(", ")
}

fn job_status(o: &Value) -> String {
    for x in list(ks(o, &["status", "conditions"])) {
        if get(x, "status").and_then(Value::as_str) == Some("True")
            && let Some(t @ ("Complete" | "Failed" | "Suspended")) =
                get(x, "type").and_then(Value::as_str)
        {
            return t.into();
        }
    }
    if ks(o, &["status", "active"]).is_some_and(py::truthy) {
        "Running".into()
    } else {
        "Pending".into()
    }
}

fn job_duration(o: &Value, c: &Mctx) -> Option<f64> {
    let start = kube_seconds(ks(o, &["status", "startTime"]), c.now)?;
    let end = kube_seconds(ks(o, &["status", "completionTime"]), c.now);
    Some(start - end.filter(|e| *e != 0.0).unwrap_or(0.0))
}

fn svc_ports(o: &Value) -> String {
    list(ks(o, &["spec", "ports"]))
        .iter()
        .map(|p| {
            let mut port = s(get(p, "port"));
            if let Some(np) = get(p, "nodePort").filter(|v| py::truthy(v)) {
                port += &format!(":{}", py::str_of(np));
            }
            format!(
                "{port}/{}",
                s_or(p.as_object().and_then(|m| m.get("protocol")), "TCP")
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn lb(o: &Value) -> String {
    let ing = list(ks(o, &["status", "loadBalancer", "ingress"]));
    let a = ing
        .iter()
        .map(|x| {
            or(or(get(x, "ip"), get(x, "hostname")), None)
                .filter(|v| py::truthy(v))
                .map(py::str_of)
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(", ");
    if !a.is_empty() {
        return a;
    }
    list(ks(o, &["spec", "externalIPs"]))
        .iter()
        .map(py::str_of)
        .collect::<Vec<_>>()
        .join(", ")
}

fn and_more(items: &[String]) -> String {
    if items.len() > 6 {
        say(
            "kube.list_and_more",
            &[
                ("list", json!(items[..6].join(", "))),
                ("n", json!(items.len() - 6)),
            ],
        )
    } else {
        items.join(", ")
    }
}

fn endpoints(o: &Value) -> String {
    let mut out = Vec::new();
    for sub in list(or(get(o, "subsets"), None)) {
        let mut ports: Vec<String> = list(or(get(sub, "ports"), None))
            .iter()
            .map(|p| s(get(p, "port")))
            .collect();
        if ports.is_empty() {
            ports.push(String::new());
        }
        for a in list(or(get(sub, "addresses"), None)) {
            for p in &ports {
                out.push(if p.is_empty() {
                    s_or(a.as_object().and_then(|m| m.get("ip")), "")
                } else {
                    format!("{}:{p}", s(get(a, "ip")))
                });
            }
        }
    }
    and_more(&out)
}

fn slice_endpoints(o: &Value) -> String {
    let ips: Vec<String> = list(or(get(o, "endpoints"), None))
        .iter()
        .flat_map(|e| list(or(get(e, "addresses"), None)).iter().map(py::str_of))
        .collect();
    and_more(&ips)
}

fn subjects(o: &Value) -> String {
    list(or(get(o, "subjects"), None))
        .iter()
        .map(|x| format!("{}/{}", s(get(x, "kind")), s(get(x, "name"))))
        .collect::<Vec<_>>()
        .join(", ")
}

fn data_keys(o: &Value) -> String {
    let mut keys: Vec<String> = or(get(o, "data"), None)
        .and_then(Value::as_object)
        .map_or(vec![], |m| m.keys().cloned().collect());
    keys.extend(
        or(get(o, "binaryData"), None)
            .and_then(Value::as_object)
            .map_or(vec![], |m| m.keys().cloned().collect()),
    );
    keys.sort();
    keys.join(", ")
}

fn node_roles(o: &Value) -> String {
    let labels = or(get(km(o), "labels"), None).and_then(Value::as_object);
    let mut roles: Vec<String> = labels
        .map(|l| {
            l.keys()
                .filter_map(|k| {
                    k.strip_prefix("node-role.kubernetes.io/")
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default();
    roles.sort();
    if roles.is_empty() {
        "<none>".into()
    } else {
        roles.join(", ")
    }
}

fn node_ip(o: &Value) -> Value {
    list(ks(o, &["status", "addresses"]))
        .iter()
        .find(|a| get(a, "type").and_then(Value::as_str) == Some("InternalIP"))
        .map_or(json!(""), |a| {
            a.get("address").cloned().unwrap_or(Value::Null)
        })
}

fn node_ready(o: &Value) -> String {
    let ready = list(ks(o, &["status", "conditions"]))
        .iter()
        .find(|x| get(x, "type").and_then(Value::as_str) == Some("Ready"));
    let state = if ready.is_some_and(|r| get(r, "status").and_then(Value::as_str) == Some("True")) {
        "Ready"
    } else {
        "NotReady"
    };
    format!(
        "{state}{}",
        if ks(o, &["spec", "unschedulable"]).is_some_and(py::truthy) {
            ", SchedulingDisabled"
        } else {
            ""
        }
    )
}

fn yes_no(b: bool) -> String {
    say(if b { "common.yes" } else { "common.no" }, &[])
}

// ---- a custom resource's columns: its definition's printer columns, each a JSONPath into the object
#[derive(Clone, Debug)]
enum Step {
    Key(String),
    All,
    Index(i64),
    Slice(Option<i64>, Option<i64>, Option<i64>),
    Filter(Vec<Step>, Option<String>, Value),
    Descend(String),
}

/// A printer column's JSONPath as steps, or None if it isn't of the subset read here.
fn kube_jsonpath(path: &str) -> Option<Vec<Step>> {
    let mut s = py::strip(path).to_string();
    if s.starts_with('{') && s.ends_with('}') && s.chars().count() >= 2 {
        let c: Vec<char> = s.chars().collect();
        s = py::strip(&c[1..c.len() - 1].iter().collect::<String>()).to_string();
    }
    if let Some(rest) = s.strip_prefix('$') {
        s = rest.to_string();
    }
    if !s.is_empty() && !s.starts_with('.') && !s.starts_with('[') {
        s = format!(".{s}");
    }
    let c: Vec<char> = s.chars().collect();
    let mut steps = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '.' && c.get(i + 1) == Some(&'.') {
            let (name, j) = jp_name(&c, i + 2)?;
            steps.push(Step::Descend(name));
            i = j;
        } else if c[i] == '.' {
            let (name, j) = jp_name(&c, i + 1)?;
            steps.push(if name == "*" {
                Step::All
            } else {
                Step::Key(name)
            });
            i = j;
        } else if c[i] == '[' {
            let end = jp_close(&c, i)?;
            let inner: String = c[i + 1..end].iter().collect();
            steps.push(jp_bracket(py::strip(&inner))?);
            i = end + 1;
        } else {
            return None;
        }
    }
    Some(steps)
}

fn jp_name(c: &[char], mut i: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    while i < c.len() && c[i] != '.' && c[i] != '[' {
        if c[i] == '\\' && i + 1 < c.len() {
            i += 1;
        }
        out.push(c[i]);
        i += 1;
    }
    (!out.is_empty()).then_some((out, i))
}

fn jp_close(c: &[char], i: usize) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, None::<char>);
    for (j, &ch) in c.iter().enumerate().skip(i) {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth -= 1;
            if depth == 0 {
                return Some(j);
            }
        }
    }
    None
}

fn jp_literal(text: &str) -> Option<Value> {
    let t = py::strip(text);
    let c: Vec<char> = t.chars().collect();
    if c.len() > 1
        && c[0] == c[c.len() - 1]
        && (c[0] == '\'' || c[0] == '"')
        && !c[1..c.len() - 1].contains(&c[0])
    {
        return Some(json!(c[1..c.len() - 1].iter().collect::<String>()));
    }
    if t == "true" || t == "false" {
        return Some(json!(t == "true"));
    }
    if t.contains('.') {
        return t.parse::<f64>().ok().map(py::float);
    }
    static INT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[+-]?\d+(?:_\d+)*$").unwrap());
    if !INT.is_match(t) {
        return None;
    }
    let digits = t.replace('_', "");
    digits
        .parse::<i64>()
        .ok()
        .map(|n| json!(n))
        .or_else(|| digits.parse::<f64>().ok().map(py::float))
}

fn jp_bracket(inner: &str) -> Option<Step> {
    if inner == "*" {
        return Some(Step::All);
    }
    static FILTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)^\?\(\s*@([^=!<>]*?)\s*(?:(==|!=|<=|>=|<|>)(.+))?\)$").unwrap()
    });
    if let Some(m) = FILTER.captures(inner) {
        let sub = match m.get(1).map(|x| x.as_str()).filter(|x| !x.is_empty()) {
            Some(p) => kube_jsonpath(p)?,
            None => vec![],
        };
        let op = m.get(2).map(|x| x.as_str().to_string());
        let value = if op.is_some() {
            jp_literal(m.get(3).unwrap().as_str())?
        } else {
            Value::Null
        };
        return Some(Step::Filter(sub, op, value));
    }
    let c: Vec<char> = inner.chars().collect();
    if c.len() > 1 && c[0] == c[c.len() - 1] && (c[0] == '\'' || c[0] == '"') {
        return Some(Step::Key(c[1..c.len() - 1].iter().collect()));
    }
    static INDEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?\d+$").unwrap());
    if INDEX.is_match(inner) {
        return inner.parse().ok().map(Step::Index);
    }
    static SLICE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(-?\d*):(-?\d*)(?::(-?\d+))?$").unwrap());
    if let Some(m) = SLICE.captures(inner) {
        let n = |i: usize| {
            m.get(i)
                .map(|x| x.as_str())
                .filter(|x| !x.is_empty())
                .and_then(|x| x.parse().ok())
        };
        return Some(Step::Slice(n(1), n(2), n(3)));
    }
    None
}

fn jp_test(x: &Value, sub: &[Step], op: &Option<String>, value: &Value) -> Option<bool> {
    let got = if sub.is_empty() {
        vec![x.clone()]
    } else {
        jsonpath_find(x, sub)?
    };
    let Some(op) = op else {
        return Some(!got.is_empty());
    };
    if got.is_empty() {
        return Some(false);
    }
    let a = &got[0];
    use std::cmp::Ordering::*;
    Some(match op.as_str() {
        "==" => py::eq(a, value),
        "!=" => !py::eq(a, value),
        "<" => py::order(a, value) == Some(Less),
        ">" => py::order(a, value) == Some(Greater),
        "<=" => matches!(py::order(a, value), Some(Less | Equal)),
        ">=" => matches!(py::order(a, value), Some(Greater | Equal)),
        _ => false,
    })
}

fn jp_descend(n: &Value, name: &str, out: &mut Vec<Value>) {
    match n {
        Value::Object(m) => {
            if let Some(v) = m.get(name) {
                out.push(v.clone());
            }
            for v in m.values() {
                jp_descend(v, name, out);
            }
        }
        Value::Array(a) => {
            for v in a {
                jp_descend(v, name, out);
            }
        }
        _ => {}
    }
}

/// Python's list slicing n[a:b:c] (None: a step of 0, a ValueError).
fn py_slice(n: &[Value], a: Option<i64>, b: Option<i64>, c: Option<i64>) -> Option<Vec<Value>> {
    let len = n.len() as i64;
    let step = c.unwrap_or(1);
    if step == 0 {
        return None;
    }
    let fix = |x: i64, lo: i64, hi: i64| {
        let x = if x < 0 { x + len } else { x };
        x.clamp(lo, hi)
    };
    let mut out = Vec::new();
    if step > 0 {
        let (start, stop) = (
            a.map_or(0, |x| fix(x, 0, len)),
            b.map_or(len, |x| fix(x, 0, len)),
        );
        let mut i = start;
        while i < stop {
            out.push(n[i as usize].clone());
            i += step;
        }
    } else {
        let (start, stop) = (
            a.map_or(len - 1, |x| fix(x, -1, len - 1)),
            b.map_or(-1, |x| fix(x, -1, len - 1)),
        );
        let mut i = start;
        while i > stop {
            out.push(n[i as usize].clone());
            i += step;
        }
    }
    Some(out)
}

/// The values at a JSONPath's steps in o ([] where it has none); None where Python raises.
fn jsonpath_find(o: &Value, steps: &[Step]) -> Option<Vec<Value>> {
    if steps.is_empty() {
        return Some(vec![]);
    }
    let mut nodes = vec![o.clone()];
    for step in steps {
        let mut out = Vec::new();
        for n in &nodes {
            match step {
                Step::Key(k) => {
                    if let Some(v) = n.as_object().and_then(|m| m.get(k)) {
                        out.push(v.clone());
                    }
                }
                Step::All => match n {
                    Value::Object(m) => out.extend(m.values().cloned()),
                    Value::Array(a) => out.extend(a.iter().cloned()),
                    _ => {}
                },
                Step::Index(i) => {
                    if let Some(a) = n.as_array() {
                        let len = a.len() as i64;
                        if -len <= *i && *i < len {
                            out.push(a[(if *i < 0 { i + len } else { *i }) as usize].clone());
                        }
                    }
                }
                Step::Slice(a, b, c) => {
                    if let Some(arr) = n.as_array() {
                        out.extend(py_slice(arr, *a, *b, *c)?);
                    }
                }
                Step::Filter(sub, op, value) => {
                    if let Some(arr) = n.as_array() {
                        for x in arr {
                            if jp_test(x, sub, op, value)? {
                                out.push(x.clone());
                            }
                        }
                    }
                }
                Step::Descend(name) => jp_descend(n, name, &mut out),
            }
        }
        nodes = out;
    }
    Some(nodes.into_iter().filter(|n| !n.is_null()).collect())
}

/// A value as kubectl prints one in a column.
fn cell_text(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) if !(n.is_i64() || n.is_u64()) => {
            let x = n.as_f64().unwrap_or(0.0);
            if x.fract() == 0.0 && x.is_finite() {
                format!("{}", x as i128)
            } else {
                x.to_string()
            }
        }
        Value::Array(a) if a.iter().all(|x| !x.is_object() && !x.is_array()) => a
            .iter()
            .filter(|x| !x.is_null())
            .map(cell_text)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(v).unwrap_or_default(),
        Value::Null => String::new(),
        _ => py::str_of(v),
    }
}

/// A printer column's cell: its text, and what it sorts by (None: by its text).
fn printer_cell(values: &[Value], kind: &str, now: f64) -> (String, Value) {
    let Some(v) = values.first() else {
        return (String::new(), Value::Null);
    };
    if kind == "date" {
        let s = if v.is_string() {
            kube_seconds(Some(v), now)
        } else {
            None
        };
        return (kube_fmt_age(s), s.map_or(Value::Null, py::float));
    }
    if (kind == "integer" || kind == "number") && v.is_number() {
        let n = if kind == "integer" && py::f(v).fract() == 0.0 && !py::is_int(v) {
            json!(py::f(v) as i64)
        } else {
            v.clone()
        };
        return (cell_text(&n), n);
    }
    (
        values
            .iter()
            .map(cell_text)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Null,
    )
}

const MUST_HOLD: &[(&str, &str)] = &[("True", "ok"), ("False", "bad"), ("Unknown", "warn")];
const FAULT: &[(&str, &str)] = &[("True", "bad"), ("Unknown", "warn")];
const HOLD: &[(&str, &str)] = &[("True", "warn")];
const PLAIN: &[(&str, &str)] = &[("True", "ok"), ("Unknown", "warn")];

fn condition_tone(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind.to_lowercase().as_str() {
        "ready" | "available" | "synced" | "healthy" | "established" | "reconciled"
        | "accepted" | "programmed" | "resolvedrefs" | "valid" => MUST_HOLD,
        "degraded" | "failed" | "stalled" => FAULT,
        "paused" | "suspended" | "fallback" => HOLD,
        _ => PLAIN,
    }
}

/// A printer column's name in the view's words: ScaleTargetKind → Scale Target Kind, READY → Ready.
fn col_title(name: &str) -> String {
    let cased: Vec<char> = name
        .chars()
        .filter(|c| c.is_lowercase() || c.is_uppercase())
        .collect();
    let upper = !cased.is_empty() && cased.iter().all(|c| !c.is_lowercase());
    let name: String = if upper && name.chars().count() > 3 {
        let mut cs = name.chars();
        let first = cs
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default();
        first + &cs.as_str().to_lowercase()
    } else {
        name.to_string()
    };
    let c: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for i in 0..c.len() {
        if i > 0 {
            let (p, x) = (c[i - 1], c[i]);
            let next_lower = c.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if (p.is_ascii_lowercase() || p.is_ascii_digit()) && x.is_ascii_uppercase()
                || p.is_ascii_uppercase() && x.is_ascii_uppercase() && next_lower
            {
                out.push(' ');
            }
        }
        out.push(c[i]);
    }
    out
}

static CONDITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\.status\.conditions\[\?\(\s*@\.type\s*==\s*['"]([\w.-]+)['"]\s*\)\]\.status$"#)
        .unwrap()
});

/// A column from a printer column ({name, type, jsonPath}).
fn printer_col(p: &Value) -> Col {
    let path = py::strip(
        &or(get(p, "jsonPath"), None)
            .map(py::str_of)
            .unwrap_or_default(),
    )
    .to_string();
    let kind = or(get(p, "type"), None)
        .map(py::str_of)
        .unwrap_or_else(|| "string".into());
    let steps = kube_jsonpath(&path);
    let tone = CONDITION.captures(&path).map(|m| condition_tone(&m[1]));
    let pname = p
        .as_object()
        .and_then(|m| m.get("name"))
        .map(py::str_of)
        .unwrap_or_default()
        .to_lowercase();
    let status = tone.is_some()
        || kind == "string" && matches!(pname.as_str(), "status" | "phase" | "state" | "health");
    let title = col_title(
        &or(get(p, "name"), None)
            .map(py::str_of)
            .unwrap_or_else(|| path.clone()),
    );
    let keyed = matches!(kind.as_str(), "integer" | "number" | "date");
    let ckind = if status {
        Some("status")
    } else if kind == "date" {
        Some("age")
    } else {
        None
    };
    let cell = move |o: &Value, c: &Mctx| {
        let values = match &steps {
            Some(st) => jsonpath_find(o, st)?,
            None => vec![],
        };
        let (text, key) = printer_cell(&values, &kind, c.now);
        Some((json!(text), if keyed { Key::V(key) } else { Key::Text }))
    };
    Arc::new(Column {
        title,
        kind: ckind,
        tone,
        cell: Box::new(cell),
        k_age: false,
    })
}

/// A custom resource's columns from its definition's printer columns, as kubectl get prints them by default.
pub(crate) fn printer_columns(namespaced: bool, printer: &[Value]) -> Vec<Col> {
    let mut cols: Vec<Col> = if namespaced {
        vec![K_NAME.clone(), K_NS.clone()]
    } else {
        vec![K_NAME.clone()]
    };
    let has_age = |cols: &Vec<Col>| cols.iter().any(|c| c.k_age);
    for p in printer {
        let path = py::strip(
            &or(get(p, "jsonPath"), None)
                .map(py::str_of)
                .unwrap_or_default(),
        )
        .to_string();
        let priority = or(get(p, "priority"), None).map_or(0.0, py::f);
        if priority > 0.0
            || path == ".metadata.name"
            || path == ".metadata.namespace"
            || path == ".metadata.creationTimestamp" && has_age(&cols)
        {
            continue;
        }
        cols.push(if path == ".metadata.creationTimestamp" {
            K_AGE.clone()
        } else {
            printer_col(p)
        });
    }
    if !has_age(&cols) {
        cols.push(K_AGE.clone());
    }
    cols
}

/// The printer columns a definition declares for a version; else its storage version's, if served.
pub(crate) fn crd_printer(crd: &Value, version: Option<&str>) -> Vec<Value> {
    let served: Vec<&Value> = list(ks(crd, &["spec", "versions"]))
        .iter()
        .filter(|v| {
            v.as_object()
                .and_then(|m| m.get("served"))
                .map_or(true, py::truthy)
        })
        .collect();
    let chosen = served
        .iter()
        .find(|v| {
            version
                .is_some_and(|w| !w.is_empty() && get(v, "name").and_then(Value::as_str) == Some(w))
        })
        .or_else(|| {
            served
                .iter()
                .find(|v| get(v, "storage").is_some_and(py::truthy))
        })
        .or(served.first())
        .copied()
        .unwrap_or(&EMPTY);
    match get(chosen, "additionalPrinterColumns") {
        Some(cols) => list(Some(cols)).to_vec(),
        None => list(ks(crd, &["spec", "additionalPrinterColumns"])).to_vec(),
    }
}

/// A kind the sidebar lists.
pub(crate) struct Page {
    pub title: String,
    pub resource: String,
    pub namespaced: bool,
    pub columns: Vec<Col>,
    pub api: String,
    pub source: &'static str,
    pub crd: Option<String>,
    pub printer: Vec<Value>,
    pub known: bool,
}

fn page(
    title: &str,
    resource: &str,
    namespaced: bool,
    columns: Vec<Col>,
    api: Option<&str>,
    source: &'static str,
) -> Arc<Page> {
    Arc::new(Page {
        title: title.into(),
        resource: resource.into(),
        namespaced,
        columns,
        api: api.filter(|a| !a.is_empty()).unwrap_or(resource).into(),
        source,
        crd: None,
        printer: vec![],
        known: false,
    })
}

fn crd_page(
    title: &str,
    crd: &str,
    namespaced: bool,
    printer: Vec<Value>,
    known: bool,
) -> Arc<Page> {
    Arc::new(Page {
        title: title.into(),
        resource: crd.into(),
        namespaced,
        columns: printer_columns(namespaced, &printer),
        api: crd.into(),
        source: "kubectl",
        crd: Some(crd.into()),
        printer,
        known,
    })
}

fn kp(name: &str, path: &str, kind: &str, priority: i64) -> Value {
    json!({"name": name, "type": kind, "jsonPath": path, "priority": priority})
}

fn kp_s(name: &str, path: &str) -> Value {
    kp(name, path, "string", 0)
}

fn kp_condition(kind: &str, field: &str) -> String {
    format!(".status.conditions[?(@.type==\"{kind}\")].{field}")
}

fn kp_age() -> Value {
    kp("Age", ".metadata.creationTimestamp", "date", 0)
}

impl Page {
    /// Is it KUBE_PODS itself?
    pub(crate) fn is_pods(&self) -> bool {
        self.crd.is_none() && self.resource == "pods" && self.source == "kubectl"
    }
}

/// Each category and its pages, as Freelens' sidebar has them.
pub(crate) static KUBE_SECTIONS: LazyLock<Vec<(&'static str, Vec<Arc<Page>>)>> =
    LazyLock::new(sections);

/// Each category's icon.
pub(crate) fn section_icon(title: &str) -> &'static str {
    match title {
        "Home" => "baude-kube-home-symbolic",
        "Nodes" => "baude-kube-nodes-symbolic",
        "Workloads" => "baude-kube-workloads-symbolic",
        "Config" => "baude-kube-config-symbolic",
        "Network" => "baude-kube-network-symbolic",
        "Storage" => "baude-kube-storage-symbolic",
        "Namespaces" => "baude-kube-namespaces-symbolic",
        "Events" => "baude-kube-events-symbolic",
        "Helm" => "baude-kube-helm-symbolic",
        "User Management" => "baude-kube-users-symbolic",
        "Custom Resources" => "baude-kube-crds-symbolic",
        "KEDA" => "baude-kube-scaling-symbolic",
        "Certificates" => "baude-kube-certificates-symbolic",
        "Monitoring" => "baude-kube-monitoring-symbolic",
        _ => "",
    }
}

fn ready_of(o: &Value) -> String {
    format!(
        "{}/{}",
        py::str_of(ks(o, &["status", "readyReplicas"]).unwrap_or(&json!(0))),
        py::str_of(ks(o, &["spec", "replicas"]).unwrap_or(&json!(0)))
    )
}

fn ready_col() -> Col {
    col("Ready", None, |o, _| {
        Some((
            json!(ready_of(o)),
            Key::V(
                ks(o, &["status", "readyReplicas"])
                    .cloned()
                    .unwrap_or(json!(0)),
            ),
        ))
    })
}

fn webhooks_col() -> Col {
    col("Webhooks", None, |o, _| {
        let n = len_of(get(o, "webhooks"))?;
        Some((json!(n.to_string()), Key::V(json!(n))))
    })
}

fn phase_col() -> Col {
    status_col("Status", |o| {
        ks(o, &["status", "phase"]).cloned().unwrap_or(json!(""))
    })
}

fn sections() -> Vec<(&'static str, Vec<Arc<Page>>)> {
    let (n, ns, age) = (K_NAME.clone(), K_NS.clone(), K_AGE.clone());
    let pods = page(
        "Pods",
        "pods",
        true,
        vec![
            n.clone(),
            ns.clone(),
            col("Containers", Some("containers"), |o, _| {
                let (r, t) = pod_ready(o);
                Some((json!(format!("{r}/{t}")), Key::V(json!([r, t]))))
            }),
            cpu_col(pod_usage),
            mem_col(pod_usage),
            col("Restarts", None, |o, _| {
                let counts: Vec<Value> = list(ks(o, &["status", "containerStatuses"]))
                    .iter()
                    .map(|x| {
                        x.as_object()
                            .and_then(|m| m.get("restartCount"))
                            .cloned()
                            .unwrap_or(json!(0))
                    })
                    .collect();
                if counts.iter().any(|c| !py::is_num(c)) {
                    return None;
                }
                let total = py::sum(&counts);
                Some((json!(py::str_of(&total)), Key::V(total)))
            }),
            tcol("Controlled By", Some("owner"), st(owner_text)),
            tcol("Node", None, ksd(&["spec", "nodeName"], "")),
            age.clone(),
            status_col("Status", |o| json!(kube_pod_status(o))),
        ],
        None,
        "kubectl",
    );
    let home = page("Home", "home", true, vec![], None, "summary");
    let nodes = page(
        "Nodes",
        "nodes",
        false,
        vec![
            n.clone(),
            cpu_col(node_usage),
            mem_col(node_usage),
            tcol("Roles", None, st(node_roles)),
            tcol(
                "Version",
                None,
                ksd(&["status", "nodeInfo", "kubeletVersion"], ""),
            ),
            tcol("Internal IP", None, |o, _| Some(node_ip(o))),
            age.clone(),
            status_col("Conditions", |o| json!(node_ready(o))),
        ],
        None,
        "kubectl",
    );
    let nn = || vec![n.clone(), ns.clone()];
    let with = |mut a: Vec<Col>, b: Vec<Col>| {
        a.extend(b);
        a
    };
    vec![
        ("Home", vec![home]),
        ("Nodes", vec![nodes]),
        (
            "Workloads",
            vec![
                pods,
                page(
                    "Deployments",
                    "deployments",
                    true,
                    with(
                        nn(),
                        vec![
                            ready_col(),
                            ncol("Desired", &["spec", "replicas"]),
                            ncol("Updated", &["status", "updatedReplicas"]),
                            ncol("Available", &["status", "availableReplicas"]),
                            age.clone(),
                            status_col("Conditions", |o| json!(true_conditions(o))),
                        ],
                    ),
                    Some("deployments.apps"),
                    "kubectl",
                ),
                page(
                    "DaemonSets",
                    "daemonsets",
                    true,
                    with(
                        nn(),
                        vec![
                            ncol("Desired", &["status", "desiredNumberScheduled"]),
                            ncol("Current", &["status", "currentNumberScheduled"]),
                            ncol("Ready", &["status", "numberReady"]),
                            ncol("Updated", &["status", "updatedNumberScheduled"]),
                            ncol("Available", &["status", "numberAvailable"]),
                            tcol("Node Selector", None, |o, _| {
                                let sel = ks(o, &["spec", "template", "spec", "nodeSelector"])
                                    .filter(|v| py::truthy(v));
                                let Some(sel) = sel else {
                                    return Some(json!(""));
                                };
                                let m = sel.as_object()?;
                                Some(json!(
                                    m.iter()
                                        .map(|(k, v)| format!("{k}={}", py::str_of(v)))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ))
                            }),
                            age.clone(),
                        ],
                    ),
                    Some("daemonsets.apps"),
                    "kubectl",
                ),
                page(
                    "StatefulSets",
                    "statefulsets",
                    true,
                    with(
                        nn(),
                        vec![
                            ready_col(),
                            ncol("Desired", &["spec", "replicas"]),
                            age.clone(),
                        ],
                    ),
                    Some("statefulsets.apps"),
                    "kubectl",
                ),
                page(
                    "ReplicaSets",
                    "replicasets",
                    true,
                    with(
                        nn(),
                        vec![
                            ncol("Desired", &["spec", "replicas"]),
                            ncol("Current", &["status", "replicas"]),
                            ncol("Ready", &["status", "readyReplicas"]),
                            age.clone(),
                        ],
                    ),
                    Some("replicasets.apps"),
                    "kubectl",
                ),
                page(
                    "Replication Controllers",
                    "replicationcontrollers",
                    true,
                    with(
                        nn(),
                        vec![
                            ncol("Desired", &["spec", "replicas"]),
                            ncol("Current", &["status", "replicas"]),
                            ncol("Ready", &["status", "readyReplicas"]),
                            age.clone(),
                        ],
                    ),
                    None,
                    "kubectl",
                ),
                page(
                    "Jobs",
                    "jobs",
                    true,
                    with(
                        nn(),
                        vec![
                            status_col("Status", |o| json!(job_status(o))),
                            ncol("Succeeded", &["status", "succeeded"]),
                            ncol("Completions", &["spec", "completions"]),
                            ncol("Parallelism", &["spec", "parallelism"]),
                            col("Duration", None, |o, c| {
                                let d = job_duration(o, c);
                                Some((
                                    json!(kube_fmt_age(d)),
                                    Key::V(match d {
                                        Some(d) if d != 0.0 => py::float(d),
                                        _ => json!(0),
                                    }),
                                ))
                            }),
                            age.clone(),
                        ],
                    ),
                    Some("jobs.batch"),
                    "kubectl",
                ),
                page(
                    "CronJobs",
                    "cronjobs",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol("Schedule", None, ksd(&["spec", "schedule"], "")),
                            tcol("Timezone", None, ksd(&["spec", "timeZone"], "")),
                            tcol(
                                "Suspended",
                                None,
                                st(|o| yes_no(ks(o, &["spec", "suspend"]).is_some_and(py::truthy))),
                            ),
                            col("Active", None, |o, _| {
                                let n = len_of(ks(o, &["status", "active"]))?;
                                Some((json!(n.to_string()), Key::V(json!(n))))
                            }),
                            age_col("Last schedule", &["status", "lastScheduleTime"]),
                            age.clone(),
                        ],
                    ),
                    Some("cronjobs.batch"),
                    "kubectl",
                ),
                crd_page(
                    "Rollouts",
                    "rollouts.argoproj.io",
                    true,
                    vec![
                        kp("Desired", ".spec.replicas", "integer", 0),
                        kp("Current", ".status.replicas", "integer", 0),
                        kp("Up-to-date", ".status.updatedReplicas", "integer", 0),
                        kp("Available", ".status.availableReplicas", "integer", 0),
                        kp_age(),
                    ],
                    true,
                ),
            ],
        ),
        (
            "Config",
            vec![
                page(
                    "ConfigMaps",
                    "configmaps",
                    true,
                    with(nn(), vec![tcol("Keys", None, st(data_keys)), age.clone()]),
                    None,
                    "kubectl",
                ),
                page(
                    "Secrets",
                    "secrets",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol("Keys", None, |o, _| {
                                Some(json!(
                                    list(o.get("keys"))
                                        .iter()
                                        .map(py::str_of)
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ))
                            }),
                            tcol("Type", None, getd("type", "")),
                            age.clone(),
                        ],
                    ),
                    None,
                    "secrets",
                ),
                page(
                    "Resource Quotas",
                    "resourcequotas",
                    true,
                    with(nn(), vec![age.clone()]),
                    None,
                    "kubectl",
                ),
                page(
                    "Limit Ranges",
                    "limitranges",
                    true,
                    with(nn(), vec![age.clone()]),
                    None,
                    "kubectl",
                ),
                page(
                    "Horizontal Pod Autoscalers",
                    "horizontalpodautoscalers",
                    true,
                    with(
                        nn(),
                        vec![
                            ncol("Min Pods", &["spec", "minReplicas"]),
                            ncol("Max Pods", &["spec", "maxReplicas"]),
                            ncol("Replicas", &["status", "currentReplicas"]),
                            age.clone(),
                        ],
                    ),
                    Some("horizontalpodautoscalers.autoscaling"),
                    "kubectl",
                ),
                page(
                    "Vertical Pod Autoscalers",
                    "verticalpodautoscalers",
                    true,
                    with(nn(), vec![age.clone()]),
                    Some("verticalpodautoscalers.autoscaling.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Pod Disruption Budgets",
                    "poddisruptionbudgets",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol(
                                "Min Available",
                                None,
                                st(|o| s_or(ks(o, &["spec", "minAvailable"]), "")),
                            ),
                            tcol(
                                "Max Unavailable",
                                None,
                                st(|o| s_or(ks(o, &["spec", "maxUnavailable"]), "")),
                            ),
                            ncol("Current Healthy", &["status", "currentHealthy"]),
                            ncol("Desired Healthy", &["status", "desiredHealthy"]),
                            age.clone(),
                        ],
                    ),
                    Some("poddisruptionbudgets.policy"),
                    "kubectl",
                ),
                page(
                    "Priority Classes",
                    "priorityclasses",
                    false,
                    vec![
                        n.clone(),
                        ncol("Value", &["value"]),
                        tcol(
                            "Global Default",
                            None,
                            st(|o| {
                                if get(o, "globalDefault").is_some_and(py::truthy) {
                                    "True"
                                } else {
                                    "False"
                                }
                                .into()
                            }),
                        ),
                        age.clone(),
                    ],
                    Some("priorityclasses.scheduling.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Runtime Classes",
                    "runtimeclasses",
                    false,
                    vec![
                        n.clone(),
                        tcol("Handler", None, getd("handler", "")),
                        age.clone(),
                    ],
                    Some("runtimeclasses.node.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Leases",
                    "leases",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol("Holder", None, ksd(&["spec", "holderIdentity"], "")),
                            age.clone(),
                        ],
                    ),
                    Some("leases.coordination.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Mutating Webhook Configurations",
                    "mutatingwebhookconfigurations",
                    false,
                    vec![n.clone(), webhooks_col(), age.clone()],
                    Some("mutatingwebhookconfigurations.admissionregistration.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Validating Webhook Configurations",
                    "validatingwebhookconfigurations",
                    false,
                    vec![n.clone(), webhooks_col(), age.clone()],
                    Some("validatingwebhookconfigurations.admissionregistration.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Validating Admission Policies",
                    "validatingadmissionpolicies",
                    false,
                    vec![n.clone(), age.clone()],
                    Some("validatingadmissionpolicies.admissionregistration.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Validating Admission Policy Bindings",
                    "validatingadmissionpolicybindings",
                    false,
                    vec![n.clone(), age.clone()],
                    Some("validatingadmissionpolicybindings.admissionregistration.k8s.io"),
                    "kubectl",
                ),
            ],
        ),
        (
            "KEDA",
            vec![
                crd_page(
                    "Scaled Objects",
                    "scaledobjects.keda.sh",
                    true,
                    keda_scaled_object(),
                    true,
                ),
                crd_page(
                    "Scaled Jobs",
                    "scaledjobs.keda.sh",
                    true,
                    keda_scaled_job(),
                    true,
                ),
                crd_page(
                    "Trigger Authentications",
                    "triggerauthentications.keda.sh",
                    true,
                    keda_trigger_auth(),
                    true,
                ),
                crd_page(
                    "Cluster Trigger Authentications",
                    "clustertriggerauthentications.keda.sh",
                    false,
                    keda_trigger_auth(),
                    true,
                ),
            ],
        ),
        (
            "Network",
            vec![
                page(
                    "Services",
                    "services",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol("Type", None, ksd(&["spec", "type"], "")),
                            tcol("Cluster IP", None, ksd(&["spec", "clusterIP"], "")),
                            tcol("External IP", None, st(lb)),
                            tcol("Ports", None, st(svc_ports)),
                            age.clone(),
                            status_col("Status", |o| {
                                json!(if ks(o, &["spec", "type"]).and_then(Value::as_str)
                                    == Some("LoadBalancer")
                                    && lb(o).is_empty()
                                {
                                    "Pending"
                                } else {
                                    "Active"
                                })
                            }),
                        ],
                    ),
                    None,
                    "kubectl",
                ),
                page(
                    "Endpoints",
                    "endpoints",
                    true,
                    with(
                        nn(),
                        vec![tcol("Endpoints", None, st(endpoints)), age.clone()],
                    ),
                    None,
                    "kubectl",
                ),
                page(
                    "Endpoint Slices",
                    "endpointslices",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol("Address Type", None, getd("addressType", "")),
                            tcol(
                                "Ports",
                                None,
                                st(|o| {
                                    list(or(get(o, "ports"), None))
                                        .iter()
                                        .map(|p| {
                                            format!(
                                                "{}/{}",
                                                s(get(p, "port")),
                                                s_or(
                                                    p.as_object().and_then(|m| m.get("protocol")),
                                                    "TCP"
                                                )
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                }),
                            ),
                            tcol("Endpoints", None, st(slice_endpoints)),
                            age.clone(),
                        ],
                    ),
                    Some("endpointslices.discovery.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Ingresses",
                    "ingresses",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol("LoadBalancers", None, st(lb)),
                            tcol(
                                "Rules",
                                None,
                                st(|o| {
                                    let mut out = Vec::new();
                                    for r in list(ks(o, &["spec", "rules"])) {
                                        for p in list(ks(r, &["http", "paths"])) {
                                            let svc =
                                                ks(p, &["backend", "service"]).unwrap_or(&EMPTY);
                                            let port = or(
                                                ks(svc, &["port", "number"]),
                                                ks(svc, &["port", "name"]),
                                            )
                                            .filter(|v| py::truthy(v))
                                            .map(py::str_of)
                                            .unwrap_or_default();
                                            let g = |o: &Value, k: &str, d: &str| {
                                                s_or(o.as_object().and_then(|m| m.get(k)), d)
                                            };
                                            out.push(format!(
                                                "{}{} → {}:{port}",
                                                g(r, "host", "*"),
                                                g(p, "path", "/"),
                                                g(svc, "name", "")
                                            ));
                                        }
                                    }
                                    out.join(", ")
                                }),
                            ),
                            age.clone(),
                        ],
                    ),
                    Some("ingresses.networking.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Ingress Classes",
                    "ingressclasses",
                    false,
                    vec![
                        n.clone(),
                        tcol("Controller", None, ksd(&["spec", "controller"], "")),
                        age.clone(),
                    ],
                    Some("ingressclasses.networking.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Network Policies",
                    "networkpolicies",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol(
                                "Policy Types",
                                None,
                                st(|o| {
                                    list(ks(o, &["spec", "policyTypes"]))
                                        .iter()
                                        .map(py::str_of)
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                }),
                            ),
                            age.clone(),
                        ],
                    ),
                    Some("networkpolicies.networking.k8s.io"),
                    "kubectl",
                ),
                crd_page(
                    "HTTP Routes",
                    "httproutes.gateway.networking.k8s.io",
                    true,
                    vec![kp_s("Hostnames", ".spec.hostnames"), kp_age()],
                    true,
                ),
                crd_page(
                    "Ingress Routes",
                    "ingressroutes.traefik.io",
                    true,
                    vec![
                        kp_s("Entry Points", ".spec.entryPoints"),
                        kp_s("Match", ".spec.routes[*].match"),
                        kp_s("Services", ".spec.routes[*].services[*].name"),
                    ],
                    true,
                ),
                crd_page(
                    "Virtual Services",
                    "virtualservices.networking.istio.io",
                    true,
                    vec![
                        kp_s("Gateways", ".spec.gateways"),
                        kp_s("Hosts", ".spec.hosts"),
                        kp_age(),
                    ],
                    true,
                ),
            ],
        ),
        (
            "Storage",
            vec![
                page(
                    "Persistent Volume Claims",
                    "persistentvolumeclaims",
                    true,
                    with(
                        nn(),
                        vec![
                            tcol(
                                "Storage class",
                                None,
                                ksd(&["spec", "storageClassName"], ""),
                            ),
                            col("Size", None, |o, _| {
                                let a = ks(o, &["status", "capacity", "storage"]);
                                let text = or(a, None).cloned().unwrap_or_else(|| {
                                    ks(o, &["spec", "resources", "requests", "storage"])
                                        .cloned()
                                        .unwrap_or(json!(""))
                                });
                                let q = or(a, ks(o, &["spec", "resources", "requests", "storage"]));
                                Some((text, Key::V(py::or0(kube_quantity(q)))))
                            }),
                            age.clone(),
                            phase_col(),
                        ],
                    ),
                    None,
                    "kubectl",
                ),
                page(
                    "Persistent Volumes",
                    "persistentvolumes",
                    false,
                    vec![
                        n.clone(),
                        tcol(
                            "Storage Class",
                            None,
                            ksd(&["spec", "storageClassName"], ""),
                        ),
                        col("Capacity", None, |o, _| {
                            let v = ks(o, &["spec", "capacity", "storage"]);
                            Some((
                                v.cloned().unwrap_or(json!("")),
                                Key::V(py::or0(kube_quantity(v))),
                            ))
                        }),
                        tcol(
                            "Claim",
                            None,
                            st(|o| {
                                [
                                    ks(o, &["spec", "claimRef", "namespace"]),
                                    ks(o, &["spec", "claimRef", "name"]),
                                ]
                                .into_iter()
                                .flatten()
                                .filter(|x| py::truthy(x))
                                .map(py::str_of)
                                .collect::<Vec<_>>()
                                .join("/")
                            }),
                        ),
                        age.clone(),
                        phase_col(),
                    ],
                    None,
                    "kubectl",
                ),
                page(
                    "Storage Classes",
                    "storageclasses",
                    false,
                    vec![
                        n.clone(),
                        tcol("Provisioner", None, getd("provisioner", "")),
                        tcol("Reclaim Policy", None, getd("reclaimPolicy", "")),
                        tcol(
                            "Default",
                            None,
                            st(|o| {
                                let a = or(get(km(o), "annotations"), None).unwrap_or(&EMPTY);
                                if get(a, "storageclass.kubernetes.io/is-default-class")
                                    .and_then(Value::as_str)
                                    == Some("true")
                                {
                                    say("common.yes", &[])
                                } else {
                                    String::new()
                                }
                            }),
                        ),
                        age.clone(),
                    ],
                    Some("storageclasses.storage.k8s.io"),
                    "kubectl",
                ),
            ],
        ),
        (
            "Namespaces",
            vec![page(
                "Namespaces",
                "namespaces",
                false,
                vec![
                    n.clone(),
                    tcol(
                        "Labels",
                        None,
                        st(|o| {
                            or(get(km(o), "labels"), None)
                                .and_then(Value::as_object)
                                .map(|l| {
                                    l.iter()
                                        .filter(|(k, _)| !k.starts_with("kubernetes.io/metadata"))
                                        .map(|(k, v)| format!("{k}={}", py::str_of(v)))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                })
                                .unwrap_or_default()
                        }),
                    ),
                    age.clone(),
                    phase_col(),
                ],
                None,
                "kubectl",
            )],
        ),
        (
            "Events",
            vec![page(
                "Events",
                "events",
                true,
                vec![
                    status_col("Type", |o| {
                        o.as_object()
                            .and_then(|m| m.get("type"))
                            .cloned()
                            .unwrap_or(json!(""))
                    }),
                    tcol("Message", None, getd("message", "")),
                    ns.clone(),
                    tcol(
                        "Involved Object",
                        None,
                        st(|o| {
                            format!(
                                "{}/{}",
                                s_or(ks(o, &["involvedObject", "kind"]), ""),
                                s_or(ks(o, &["involvedObject", "name"]), "")
                            )
                        }),
                    ),
                    tcol("Source", None, |o, _| {
                        Some(
                            or(
                                or(
                                    ks(o, &["source", "component"]),
                                    get(o, "reportingComponent"),
                                ),
                                None,
                            )
                            .filter(|v| py::truthy(v))
                            .cloned()
                            .unwrap_or(json!("")),
                        )
                    }),
                    ncol("Count", &["count"]),
                    age.clone(),
                    col("Last Seen", Some("age"), |o, c| {
                        let s =
                            kube_seconds(or(get(o, "lastTimestamp"), get(o, "eventTime")), c.now);
                        Some((
                            json!(kube_fmt_age(s)),
                            Key::V(s.map_or(Value::Null, py::float)),
                        ))
                    }),
                ],
                None,
                "kubectl",
            )],
        ),
        (
            "Helm",
            vec![page(
                "Releases",
                "releases",
                true,
                with(
                    nn(),
                    vec![
                        tcol("Chart", None, getd("chart", "")),
                        col("Revision", None, |o, _| {
                            let text = s_or(o.as_object().and_then(|m| m.get("revision")), "");
                            let key = match get(o, "revision").filter(|v| py::truthy(v)) {
                                None => json!(0),
                                Some(v) if py::is_int(v) => v.clone(),
                                Some(Value::Number(n)) => json!(n.as_f64().unwrap_or(0.0) as i64),
                                Some(v) => json!(py::strip(&py::str_of(v)).parse::<i64>().ok()?),
                            };
                            Some((json!(text), Key::V(key)))
                        }),
                        tcol("App Version", None, getd("app_version", "")),
                        status_col("Status", |o| {
                            o.as_object()
                                .and_then(|m| m.get("status"))
                                .cloned()
                                .unwrap_or(json!(""))
                        }),
                        tcol(
                            "Updated",
                            None,
                            st(|o| {
                                s_or(o.as_object().and_then(|m| m.get("updated")), "")
                                    .chars()
                                    .take(19)
                                    .collect()
                            }),
                        ),
                    ],
                ),
                Some(""),
                "helm",
            )],
        ),
        (
            "User Management",
            vec![
                page(
                    "Service Accounts",
                    "serviceaccounts",
                    true,
                    with(nn(), vec![age.clone()]),
                    None,
                    "kubectl",
                ),
                page(
                    "Cluster Roles",
                    "clusterroles",
                    false,
                    vec![n.clone(), age.clone()],
                    Some("clusterroles.rbac.authorization.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Roles",
                    "roles",
                    true,
                    with(nn(), vec![age.clone()]),
                    Some("roles.rbac.authorization.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Cluster Role Bindings",
                    "clusterrolebindings",
                    false,
                    vec![n.clone(), tcol("Bindings", None, st(subjects)), age.clone()],
                    Some("clusterrolebindings.rbac.authorization.k8s.io"),
                    "kubectl",
                ),
                page(
                    "Role Bindings",
                    "rolebindings",
                    true,
                    with(
                        nn(),
                        vec![tcol("Bindings", None, st(subjects)), age.clone()],
                    ),
                    Some("rolebindings.rbac.authorization.k8s.io"),
                    "kubectl",
                ),
            ],
        ),
        (
            "Certificates",
            vec![
                crd_page(
                    "Certificates",
                    "certificates.cert-manager.io",
                    true,
                    cert_manager_certificate(),
                    true,
                ),
                crd_page(
                    "Issuers",
                    "issuers.cert-manager.io",
                    true,
                    cert_manager_issuer(),
                    true,
                ),
                crd_page(
                    "Cluster Issuers",
                    "clusterissuers.cert-manager.io",
                    false,
                    cert_manager_issuer(),
                    true,
                ),
            ],
        ),
        (
            "Monitoring",
            vec![
                crd_page(
                    "Service Monitors",
                    "servicemonitors.monitoring.coreos.com",
                    true,
                    vec![
                        kp_s("Ports", ".spec.endpoints[*].port"),
                        kp_s("Job Label", ".spec.jobLabel"),
                    ],
                    true,
                ),
                crd_page(
                    "Pod Monitors",
                    "podmonitors.monitoring.coreos.com",
                    true,
                    vec![
                        kp_s("Ports", ".spec.podMetricsEndpoints[*].port"),
                        kp_s("Job Label", ".spec.jobLabel"),
                    ],
                    true,
                ),
                crd_page(
                    "Prometheus Rules",
                    "prometheusrules.monitoring.coreos.com",
                    true,
                    vec![kp_s("Groups", ".spec.groups[*].name")],
                    true,
                ),
            ],
        ),
        (
            "Custom Resources",
            vec![page(
                "Definitions",
                "customresourcedefinitions",
                false,
                vec![
                    tcol(
                        "Resource",
                        Some("name"),
                        ksd(&["spec", "names", "kind"], ""),
                    ),
                    tcol("Group", None, ksd(&["spec", "group"], "")),
                    tcol("Version", None, |o, _| {
                        Some(
                            list(ks(o, &["spec", "versions"]))
                                .iter()
                                .find(|v| get(v, "storage").is_some_and(py::truthy))
                                .map_or(json!(""), |v| {
                                    v.get("name").cloned().unwrap_or(Value::Null)
                                }),
                        )
                    }),
                    tcol("Scope", None, ksd(&["spec", "scope"], "")),
                    age.clone(),
                ],
                Some("customresourcedefinitions.apiextensions.k8s.io"),
                "kubectl",
            )],
        ),
    ]
}

fn keda_scaled_object() -> Vec<Value> {
    vec![
        kp_s("ScaleTargetKind", ".status.scaleTargetKind"),
        kp_s("ScaleTargetName", ".spec.scaleTargetRef.name"),
        kp("Min", ".spec.minReplicaCount", "integer", 0),
        kp("Max", ".spec.maxReplicaCount", "integer", 0),
        kp_s("Triggers", ".spec.triggers[*].type"),
        kp_s("Authentication", ".spec.triggers[*].authenticationRef.name"),
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp_s("Active", &kp_condition("Active", "status")),
        kp_s("Fallback", &kp_condition("Fallback", "status")),
        kp_s("Paused", &kp_condition("Paused", "status")),
        kp_age(),
    ]
}

fn keda_scaled_job() -> Vec<Value> {
    vec![
        kp("Min", ".spec.minReplicaCount", "integer", 0),
        kp("Max", ".spec.maxReplicaCount", "integer", 0),
        kp_s("Triggers", ".spec.triggers[*].type"),
        kp_s("Authentication", ".spec.triggers[*].authenticationRef.name"),
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp_s("Active", &kp_condition("Active", "status")),
        kp_s("Paused", &kp_condition("Paused", "status")),
        kp_age(),
    ]
}

fn keda_trigger_auth() -> Vec<Value> {
    vec![
        kp_s("PodIdentity", ".spec.podIdentity.provider"),
        kp_s("Secret", ".spec.secretTargetRef[*].name"),
        kp_s("Env", ".spec.env[*].name"),
        kp_s("VaultAddress", ".spec.hashiCorpVault.address"),
        kp("ScaledObjects", ".status.scaledobjects", "string", 1),
        kp("ScaledJobs", ".status.scaledjobs", "string", 1),
    ]
}

fn cert_manager_certificate() -> Vec<Value> {
    vec![
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp_s("Secret", ".spec.secretName"),
        kp("Issuer", ".spec.issuerRef.name", "string", 1),
        kp("Status", &kp_condition("Ready", "message"), "string", 1),
        kp_age(),
    ]
}

fn cert_manager_issuer() -> Vec<Value> {
    vec![
        kp_s("Ready", &kp_condition("Ready", "status")),
        kp("Status", &kp_condition("Ready", "message"), "string", 1),
        kp_age(),
    ]
}

/// A page by its resource (PAGES).
pub(crate) fn page_of(resource: &str) -> Option<Arc<Page>> {
    KUBE_SECTIONS
        .iter()
        .flat_map(|(_, ps)| ps.iter())
        .filter(|p| p.resource == resource)
        .last()
        .cloned()
}

/// The page for a custom resource's objects (from its definition).
pub(crate) fn kube_custom_page(crd: &Value) -> Arc<Page> {
    let names = ks(crd, &["spec", "names"]).unwrap_or(&EMPTY);
    let group = ks(crd, &["spec", "group"])
        .map(py::str_of)
        .unwrap_or_default();
    let title = or(get(names, "kind"), None)
        .map(py::str_of)
        .unwrap_or_else(|| s_or(names.as_object().and_then(|m| m.get("plural")), "?"));
    let plural = s(get(names, "plural"));
    crd_page(
        &title,
        &format!("{plural}.{group}"),
        ks(crd, &["spec", "scope"]).and_then(Value::as_str) == Some("Namespaced"),
        crd_printer(crd, None),
        false,
    )
}

type Printers = HashMap<(String, String), (Instant, Option<Value>)>;
static PRINTERS: LazyLock<Mutex<Printers>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// What's kept of a context's definitions let go of (KUBE_FORGET).
pub(crate) fn forget(context: &str) {
    PRINTERS.lock().unwrap().retain(|k, _| k.0 != context);
}

/// A page's columns on a context: a custom resource's are its definition's printer columns as this cluster has them.
pub(crate) fn kube_page_columns(context: &str, page: &Page, items: &[Value]) -> Vec<Col> {
    let Some(crd_name) = page.crd.as_deref().filter(|c| !c.is_empty()) else {
        return page.columns.clone();
    };
    let crd = kube_page_crd(context, crd_name);
    let version = items.iter().find_map(|i| {
        get(i, "apiVersion").filter(|v| py::truthy(v)).map(|v| {
            py::str_of(v)
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string()
        })
    });
    let printer = crd
        .map(|c| crd_printer(&c, version.as_deref()))
        .unwrap_or_default();
    printer_columns(
        page.namespaced,
        if printer.is_empty() {
            &page.printer
        } else {
            &printer
        },
    )
}

fn kube_page_crd(context: &str, crd: &str) -> Option<Value> {
    let key = (context.to_string(), crd.to_string());
    if let Some((when, got)) = PRINTERS.lock().unwrap().get(&key)
        && when.elapsed().as_secs_f64() < 60.0
    {
        return got.clone();
    }
    let read = (|| {
        let text = kube_get(context, &["customresourcedefinitions", crd, "-o", "json"]).ok()?;
        let full = loads(if text.is_empty() { "{}" } else { &text }).ok()?;
        let spec = full.as_object()?.get("spec").filter(|s| py::truthy(s));
        let versions: Vec<Value> = list(ks(&full, &["spec", "versions"]))
            .iter()
            .map(|v| {
                let m = v.as_object()?;
                let mut o = Map::new();
                for k in ["name", "served", "storage", "additionalPrinterColumns"] {
                    if let Some(x) = m.get(k) {
                        o.insert(k.into(), x.clone());
                    }
                }
                Some(Value::Object(o))
            })
            .collect::<Option<_>>()?;
        let mut spec_out = Map::new();
        spec_out.insert("versions".into(), Value::Array(versions));
        if let Some(apc) = spec
            .and_then(|s| s.as_object())
            .and_then(|s| s.get("additionalPrinterColumns"))
        {
            spec_out.insert("additionalPrinterColumns".into(), apc.clone());
        }
        Some(json!({"spec": spec_out}))
    })();
    PRINTERS
        .lock()
        .unwrap()
        .insert(key, (Instant::now(), read.clone()));
    read
}

const SECRETS_TEMPLATE: &str = "{{range .items}}{{.metadata.namespace}}{{\"\\t\"}}{{.metadata.name}}{{\"\\t\"}}{{.type}}{{\"\\t\"}}{{.metadata.creationTimestamp}}{{\"\\t\"}}{{range $k, $v := .data}}{{$k}},{{end}}{{\"\\n\"}}{{end}}";

/// A page's objects in a context: [object]; a Secret is {metadata, type, keys} only.
pub(crate) fn kube_list(
    context: &str,
    page: &Page,
    selector: Option<&str>,
) -> Result<Vec<Value>, KErr> {
    if page.source == "helm" {
        let args: Vec<String> = [
            "list",
            "--all-namespaces",
            "--output",
            "json",
            "--kube-context",
            context,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let text = kube_run("helm", &args, 30.0, None)?;
        let got = loads(if text.is_empty() { "[]" } else { &text })?;
        return Ok(match got {
            Value::Array(a) => a,
            Value::Object(o) => o.keys().map(|k| json!(k)).collect(),
            other => vec![other],
        });
    }
    if page.source == "secrets" {
        let fmt = format!("go-template={SECRETS_TEMPLATE}");
        let text = kube_get(context, &["secrets", "--all-namespaces", "-o", &fmt])?;
        let mut out = Vec::new();
        for line in py::splitlines(&text) {
            let parts: Vec<&str> = line.split('\t').collect();
            if let [ns, name, kind, created, keys] = parts[..] {
                out.push(json!({"metadata": {"namespace": ns, "name": name, "creationTimestamp": created},
                    "type": kind, "keys": keys.split(',').filter(|k| !k.is_empty()).collect::<Vec<_>>()}));
            }
        }
        return Ok(out);
    }
    let mut args = vec![page.resource.as_str(), "-o", "json"];
    if page.namespaced {
        args.push("--all-namespaces");
    }
    if let Some(sel) = selector.filter(|s| !s.is_empty()) {
        args.extend(["-l", sel]);
    }
    let text = kube_get(context, &args)?;
    let got = loads(if text.is_empty() { "{}" } else { &text })?;
    Ok(list(get(&got, "items").filter(|v| py::truthy(v))).to_vec())
}

/// What a page's rows are made with: now, and the pods' or nodes' CPU and memory if it shows them.
pub(crate) fn kube_metrics_ctx(context: &str, page: &Page) -> Mctx {
    let mut ctx = Mctx {
        now: crate::state::now(),
        metrics: None,
        node_metrics: None,
    };
    if page.is_pods() {
        ctx.metrics = kube_pod_metrics(context).map(Arc::new);
    } else if page.resource == "nodes" {
        ctx.node_metrics = kube_node_metrics(context).map(Arc::new);
    }
    ctx
}

/// The metrics API's answer: each pod's (its containers') or node's use.
#[derive(Default, Deserialize)]
struct MetricsList {
    #[serde(default)]
    items: Vec<MetricsItem>,
}

#[derive(Default, Deserialize)]
struct MetricsItem {
    #[serde(default)]
    metadata: MetricsMeta,
    #[serde(default)]
    containers: Vec<MetricsItem>,
    #[serde(default)]
    usage: Option<BTreeMap<String, Quantity>>,
}

#[derive(Default, Deserialize)]
struct MetricsMeta {
    #[serde(default)]
    namespace: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

impl MetricsItem {
    /// (cores, bytes) it's using (0 where it doesn't say).
    fn used(&self) -> (f64, f64) {
        let q = |k: &str| {
            self.usage
                .as_ref()
                .and_then(|u| u.get(k))
                .and_then(Quantity::value)
                .unwrap_or(0.0)
        };
        (q("cpu"), q("memory"))
    }
}

fn raw_metrics(context: &str, what: &str) -> Option<MetricsList> {
    let text = kube_get(
        context,
        &["--raw", &format!("/apis/metrics.k8s.io/v1beta1/{what}")],
    )
    .ok()?;
    serde_json::from_str(if text.is_empty() { "{}" } else { &text }).ok()
}

/// {(namespace, pod): (cores, bytes)} from the metrics API, the pod's containers summed; None without one.
pub(crate) fn kube_pod_metrics(context: &str) -> Option<PodMetrics> {
    let raw = raw_metrics(context, "pods")?;
    Some(
        raw.items
            .iter()
            .map(|p| {
                let used = p
                    .containers
                    .iter()
                    .map(MetricsItem::used)
                    .fold((0.0, 0.0), |a, u| (a.0 + u.0, a.1 + u.1));
                (
                    (p.metadata.namespace.clone(), p.metadata.name.clone()),
                    used,
                )
            })
            .collect(),
    )
}

pub(crate) fn kube_node_metrics(context: &str) -> Option<NodeMetrics> {
    let raw = raw_metrics(context, "nodes")?;
    Some(
        raw.items
            .iter()
            .map(|n| (n.metadata.name.clone(), n.used()))
            .collect(),
    )
}

/// A row: its texts, sort keys and object.
pub(crate) struct Row<'a> {
    pub texts: Vec<String>,
    // (sort keys: a text or a number, as the schema's KubeRow keys are any JSON)
    pub keys: Vec<Value>,
    pub name: String,
    pub namespace: String,
    // (the object: any kind's, as kubectl gives it, free form)
    pub raw: &'a Value,
}

/// Each object as a row; a column that fails on an odd object is blank.
pub(crate) fn kube_rows<'a>(items: &'a [Value], ctx: &Mctx, columns: &[Col]) -> Vec<Row<'a>> {
    items
        .iter()
        .map(|o| {
            let (mut texts, mut keys) = (Vec::new(), Vec::new());
            for c in columns {
                match (c.cell)(o, ctx) {
                    Some((text, key)) => {
                        let shown = if text.is_null() {
                            String::new()
                        } else {
                            py::str_of(&text)
                        };
                        keys.push(match key {
                            Key::V(v) => v,
                            Key::Text => json!(if py::truthy(&text) {
                                py::lower(&py::str_of(&text))
                            } else {
                                String::new()
                            }),
                        });
                        texts.push(shown);
                    }
                    None => {
                        texts.push(String::new());
                        keys.push(json!(""));
                    }
                }
            }
            let name = or(get(km(o), "name"), None)
                .or_else(|| o.as_object().and_then(|m| m.get("name")))
                .map(py::str_of)
                .unwrap_or_default();
            let namespace = or(or(get(km(o), "namespace"), get(o, "namespace")), None)
                .filter(|v| py::truthy(v))
                .map(py::str_of)
                .unwrap_or_default();
            Row {
                texts,
                keys,
                name,
                namespace,
                raw: o,
            }
        })
        .collect()
}

/// A status cell's tone, from its text: the first of several, by the column's own reading or the common one.
pub(crate) fn kube_cell_tone(c: &Column, text: &str) -> Option<&'static str> {
    let first = py::strip(text.split(',').next().unwrap_or_default());
    match c.tone {
        Some(tones) => tones.iter().find(|(k, _)| *k == first).map(|(_, v)| *v),
        None => kube_status_tone(first),
    }
}

// ---------------------------------------------------------------- Home: the whole stack's CPU and memory
/// A container's (or a pod's overhead's) resources: its requests and limits, by resource, as quantities.
#[derive(Clone, Debug, Default, Deserialize)]
struct Resources {
    #[serde(default)]
    requests: Option<BTreeMap<String, Quantity>>,
    #[serde(default)]
    limits: Option<BTreeMap<String, Quantity>>,
}

/// A Kubernetes quantity as kubectl writes it: a text ("250m", "64Mi") or a number.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Quantity {
    Text(String),
    Number(f64),
    // (anything else: no quantity)
    Other(serde::de::IgnoredAny),
}

impl Quantity {
    pub(crate) fn value(&self) -> Option<f64> {
        match self {
            Quantity::Text(t) => quantity(t),
            Quantity::Number(n) if *n != 0.0 => quantity(&n.to_string()),
            _ => None,
        }
    }
}

/// [cpu request, cpu limit, memory request, memory limit], None where it says none.
type Asks = [Option<f64>; 4];

impl Resources {
    fn asks(&self) -> Asks {
        let q = |m: &Option<BTreeMap<String, Quantity>>, k: &str| m.as_ref()?.get(k)?.value();
        [
            q(&self.requests, "cpu"),
            q(&self.limits, "cpu"),
            q(&self.requests, "memory"),
            q(&self.limits, "memory"),
        ]
    }
}

/// A pod's containers as KUBE_SUMMARY_PODS has them: each one's resources (an init container's, whether it's a
/// sidecar: restartPolicy Always), and its overhead.
#[derive(Default)]
struct PodAsks {
    overhead: Resources,
    containers: Vec<Resources>,
    init: Vec<(bool, Resources)>,
}

impl PodAsks {
    /// What it asks of its node, as the scheduler reckons it.
    fn asks(&self) -> Asks {
        let running: Vec<Asks> = self.containers.iter().map(Resources::asks).collect();
        let init: Vec<(bool, Asks)> = self.init.iter().map(|(s, r)| (*s, r.asks())).collect();
        let overhead = Resources {
            requests: self.overhead.requests.clone(),
            limits: None,
        }
        .asks();
        let mut out = [None; 4];
        for (i, slot) in out.iter_mut().enumerate() {
            let extra = overhead[if i < 2 { 0 } else { 2 }];
            if running
                .iter()
                .chain(init.iter().map(|(_, a)| a))
                .all(|a| a[i].is_none())
            {
                *slot = if i == 0 || i == 2 { extra } else { None };
                continue;
            }
            let mut total: f64 = running.iter().map(|a| a[i].unwrap_or(0.0)).sum();
            let (mut sidecars, mut peak) = (0.0f64, 0.0f64);
            for (sidecar, a) in &init {
                let v = a[i].unwrap_or(0.0);
                if *sidecar {
                    total += v;
                    sidecars += v;
                    peak = peak.max(sidecars);
                } else {
                    peak = peak.max(v + sidecars);
                }
            }
            *slot = Some(total.max(peak) + extra.unwrap_or(0.0));
        }
        out
    }
}

/// A resources map kubectl's jsonpath wrote ("" or {} for none).
fn resources(text: &str) -> Resources {
    if py::strip(text).is_empty() {
        return Resources::default();
    }
    serde_json::from_str(text).unwrap_or_default()
}

/// A pod Home counts: namespace, name, node, what it asks.
pub(crate) type SummaryPod = (String, String, String, Asks);

/// KUBE_SUMMARY_PODS's lines as the pods they're of.
pub(crate) fn kube_summary_pods(text: &str) -> Vec<SummaryPod> {
    let mut pods: Vec<(String, String, String, PodAsks)> = Vec::new();
    for line in py::splitlines(text) {
        let (kind, rest) = line.split_once('\t').unwrap_or((line, ""));
        if kind == "pod" {
            let mut parts: Vec<String> = rest.splitn(4, '\t').map(str::to_owned).collect();
            parts.resize(4, String::new());
            // (its overhead: what the pod itself asks, as requests)
            let overhead: Option<BTreeMap<String, Quantity>> = Some(&parts[3])
                .filter(|t| !py::strip(t).is_empty())
                .and_then(|t| serde_json::from_str(t).ok());
            let pod = PodAsks {
                overhead: Resources {
                    requests: overhead,
                    limits: None,
                },
                ..Default::default()
            };
            pods.push((parts[0].clone(), parts[1].clone(), parts[2].clone(), pod));
        } else if (kind == "init" || kind == "container")
            && let Some(last) = pods.last_mut()
        {
            let (policy, text) = rest.split_once('\t').unwrap_or((rest, ""));
            let r = resources(text);
            if kind == "init" {
                last.3.init.push((policy == "Always", r));
            } else {
                last.3.containers.push(r);
            }
        }
    }
    pods.into_iter()
        .map(|(ns, name, node, p)| (ns, name, node, p.asks()))
        .collect()
}

/// The pods' CPU and memory in use, by (namespace, pod), or the nodes', by node: (cores, bytes).
pub(crate) type PodMetrics = HashMap<(Option<String>, Option<String>), (f64, f64)>;
pub(crate) type NodeMetrics = HashMap<Option<String>, (f64, f64)>;

/// What Home is made of: the pods that hold on to their node's CPU and memory, the nodes, the pods' use.
pub(crate) struct SummaryRead {
    pub pods: Vec<SummaryPod>,
    pub nodes: Option<Vec<(String, Option<f64>, Option<f64>)>>,
    pub metrics: Option<PodMetrics>,
}

const KUBE_SUMMARY_PODS: &str = r#"jsonpath={range .items[*]}{"pod\t"}{.metadata.namespace}{"\t"}{.metadata.name}{"\t"}{.spec.nodeName}{"\t"}{.spec.overhead}{"\n"}{range .spec.initContainers[*]}{"init\t"}{.restartPolicy}{"\t"}{.resources}{"\n"}{end}{range .spec.containers[*]}{"container\t\t"}{.resources}{"\n"}{end}{end}"#;

pub(crate) fn kube_summary_read(context: &str) -> Result<SummaryRead, KErr> {
    let pods = kube_summary_pods(&kube_get(
        context,
        &[
            "pods",
            "--all-namespaces",
            "--field-selector=status.phase!=Succeeded,status.phase!=Failed",
            "-o",
            KUBE_SUMMARY_PODS,
        ],
    )?);
    let nodes = kube_get(
        context,
        &["nodes", "-o", "custom-columns=NAME:.metadata.name,CPU:.status.allocatable.cpu,MEMORY:.status.allocatable.memory", "--no-headers"],
    )
    .ok()
    .map(|text| {
        py::splitlines(&text)
            .iter()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split_whitespace().collect();
                (parts.len() == 3).then(|| (parts[0].to_string(), quantity(parts[1]), quantity(parts[2])))
            })
            .collect()
    });
    Ok(SummaryRead {
        pods,
        nodes,
        metrics: kube_pod_metrics(context),
    })
}

/// What a namespace's (or a node's, or all) pods add up to.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tally {
    pub cpu_requests: f64,
    /// None without metrics.
    pub cpu_used: Option<f64>,
    /// None where none says a limit.
    pub cpu_limits: Option<f64>,
    pub memory_requests: f64,
    pub memory_used: Option<f64>,
    pub memory_limits: Option<f64>,
    pub pods: i64,
}

impl Tally {
    fn blank(metrics: bool) -> Tally {
        let used = metrics.then_some(0.0);
        Tally {
            cpu_used: used,
            memory_used: used,
            ..Default::default()
        }
    }
}

pub(crate) struct Tallies {
    pub total: Tally,
    pub namespaces: Vec<(String, Tally)>,
    pub nodes: Vec<(String, Tally)>,
}

/// read's pods in namespaces (None: every one) added up by namespace and by node.
pub(crate) fn kube_tally(read: &SummaryRead, namespaces: Option<&[String]>) -> Tallies {
    let metrics = read.metrics.as_ref();
    let blank = || Tally::blank(metrics.is_some());
    let add = |into: &mut Tally, ns: &str, name: &str, a: &Asks| {
        let used = metrics.and_then(|m| m.get(&(Some(ns.to_string()), Some(name.to_string()))));
        let plus = |to: &mut Option<f64>, v: Option<f64>| {
            if let Some(v) = v {
                *to = Some(to.unwrap_or(0.0) + v);
            }
        };
        into.cpu_requests += a[0].unwrap_or(0.0);
        plus(&mut into.cpu_used, used.map(|u| u.0));
        plus(&mut into.cpu_limits, a[1]);
        into.memory_requests += a[2].unwrap_or(0.0);
        plus(&mut into.memory_used, used.map(|u| u.1));
        plus(&mut into.memory_limits, a[3]);
        into.pods += 1;
    };
    let mut total = blank();
    let (mut by_ns, mut by_node): (Vec<(String, Tally)>, Vec<(String, Tally)>) = (vec![], vec![]);
    fn slot<'a>(
        v: &'a mut Vec<(String, Tally)>,
        k: &str,
        blank: impl Fn() -> Tally,
    ) -> &'a mut Tally {
        let i = match v.iter().position(|(x, _)| x == k) {
            Some(i) => i,
            None => {
                v.push((k.to_string(), blank()));
                v.len() - 1
            }
        };
        &mut v[i].1
    }
    for (ns, name, node, a) in &read.pods {
        if namespaces.is_some_and(|n| !n.contains(ns)) {
            continue;
        }
        add(&mut total, ns, name, a);
        add(slot(&mut by_ns, ns, blank), ns, name, a);
        add(slot(&mut by_node, node, blank), ns, name, a);
    }
    Tallies {
        total,
        namespaces: by_ns,
        nodes: by_node,
    }
}

fn fmt_cores(n: Option<f64>) -> String {
    match n {
        None => "N/A".into(),
        Some(n) => format!("{n:.2}"),
    }
}

fn share(n: Option<f64>, of: Option<f64>) -> String {
    match (n, of.filter(|o| *o != 0.0)) {
        (Some(n), Some(of)) => format!("{}%", py::round(100.0 * n / of)),
        _ => String::new(),
    }
}

/// Python's round(x, 2).
fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

fn num(n: f64) -> serde_json::Number {
    crate::state::number(n)
}

fn kube_use(
    title: &str,
    requests: f64,
    used: Option<f64>,
    limits: Option<f64>,
    allocatable: Option<f64>,
    memory: bool,
) -> wire::KubeUse {
    let fmt = |v: Option<f64>| if memory { fmt_bytes(v) } else { fmt_cores(v) };
    let alloc = match allocatable {
        None => String::new(),
        Some(a) if memory => fmt_bytes(Some(a)),
        Some(a) => {
            let n = if a % 1.0 != 0.0 {
                json!(round2(a))
            } else {
                json!(a as i64)
            };
            say("kube.cores", &[("n", n)])
        }
    };
    wire::KubeUse {
        title: Some(title.to_owned()),
        requests: Some(num(requests)),
        used: Some(used.map(num)),
        limits: Some(limits.map(num)),
        allocatable: Some(allocatable.map(num)),
        cells: Some(vec![
            fmt(Some(requests)),
            fmt(used),
            if limits.is_none() {
                "–".to_string()
            } else {
                fmt(limits)
            },
            alloc,
        ]),
        shares: Some(vec![
            share(Some(requests), allocatable),
            share(used, allocatable),
            share(limits, allocatable),
        ]),
    }
}

pub(crate) const KUBE_SHARES_SHOWN: i64 = 10;

fn kcol(
    title: &str,
    kind: wire::KubeShareColumnKind,
    of: Option<[i64; 2]>,
) -> wire::KubeShareColumn {
    wire::KubeShareColumn {
        title: title.to_owned(),
        kind,
        of: of.map(|of| of.iter().map(|i| (*i).into()).collect()),
    }
}

fn pct(n: Option<f64>, of: Option<f64>) -> Option<f64> {
    Some(100.0 * n? / of.filter(|o| *o != 0.0)?)
}

fn fmt_cell(kind: wire::KubeShareColumnKind, n: Option<f64>, none: &str) -> String {
    use wire::KubeShareColumnKind as K;
    match (kind, n) {
        (K::Share, None) => "–".into(),
        (K::Share, Some(n)) => format!("{}%", py::round(n)),
        (K::Count, n) => format!("{}", n.unwrap_or(0.0) as i64),
        (_, None) => none.into(),
        (K::Bytes, n) => fmt_bytes(n),
        (_, n) => fmt_cores(n),
    }
}

fn none_text(column: &wire::KubeShareColumn, metrics: bool) -> &'static str {
    use wire::KubeShareColumnKind as K;
    if !metrics && matches!(column.kind, K::Cores | K::Bytes) && column.title.ends_with(" used") {
        "N/A"
    } else {
        "–"
    }
}

/// Home's numbers (KubeSummary, its history aside).
pub(crate) fn kube_summary(read: &SummaryRead, namespaces: Option<&[String]>) -> wire::KubeSummary {
    use wire::KubeShareColumnKind as K;
    let tally = kube_tally(read, namespaces);
    let nodes = read.nodes.as_ref().filter(|n| !n.is_empty());
    let alloc_cpu = nodes.map(|ns| ns.iter().map(|n| n.1.unwrap_or(0.0)).sum::<f64>());
    let alloc_mem = nodes.map(|ns| ns.iter().map(|n| n.2.unwrap_or(0.0)).sum::<f64>());
    let metrics = read.metrics.is_some();
    let t = &tally.total;
    let ns_columns = vec![
        kcol("Namespace", K::Name, None),
        kcol("Pods", K::Count, None),
        kcol("CPU requested", K::Cores, None),
        kcol("CPU used", K::Cores, None),
        kcol("CPU limits", K::Cores, None),
        kcol("CPU % of requests", K::Share, Some([3, 2])),
        kcol("CPU % of limits", K::Share, Some([3, 4])),
        kcol("Memory requested", K::Bytes, None),
        kcol("Memory used", K::Bytes, None),
        kcol("Memory limits", K::Bytes, None),
        kcol("Memory % of requests", K::Share, Some([8, 7])),
        kcol("Memory % of limits", K::Share, Some([8, 9])),
    ];
    let node_columns = vec![
        kcol("Node", K::Name, None),
        kcol("Pods", K::Count, None),
        kcol("CPU requested", K::Cores, None),
        kcol("CPU used", K::Cores, None),
        kcol("CPU limits", K::Cores, None),
        kcol("CPU allocatable", K::Cores, None),
        kcol("Memory requested", K::Bytes, None),
        kcol("Memory used", K::Bytes, None),
        kcol("Memory limits", K::Bytes, None),
        kcol("Memory allocatable", K::Bytes, None),
    ];
    // (a row, and its numbers: what it's sorted by)
    let share_row =
        |name: &str, title: &str, numbers: Vec<Option<f64>>, columns: &[wire::KubeShareColumn]| {
            let mut keys = vec![json!(py::lower(title))];
            keys.extend(numbers.iter().map(|n| n.map_or(Value::Null, |n| json!(n))));
            let mut cells = vec![title.to_owned()];
            cells.extend(
                columns[1..]
                    .iter()
                    .zip(&numbers)
                    .map(|(c, n)| fmt_cell(c.kind, *n, none_text(c, metrics))),
            );
            let row = wire::KubeShare {
                name: Some(name.to_owned()),
                cells: Some(cells),
                keys: Some(keys),
            };
            (row, numbers, py::lower(title))
        };
    let ns_numbers = |v: &Tally| {
        let cpu_req = Some(v.cpu_requests).filter(|r| *r != 0.0);
        let mem_req = Some(v.memory_requests).filter(|r| *r != 0.0);
        vec![
            Some(v.pods as f64),
            Some(v.cpu_requests),
            v.cpu_used,
            v.cpu_limits,
            pct(v.cpu_used, cpu_req),
            pct(v.cpu_used, v.cpu_limits),
            Some(v.memory_requests),
            v.memory_used,
            v.memory_limits,
            pct(v.memory_used, mem_req),
            pct(v.memory_used, v.memory_limits),
        ]
    };
    // (the most CPU used first, then the most requested, then by name)
    let busiest = |mut rows: Vec<(wire::KubeShare, Vec<Option<f64>>, String)>| {
        let k = |(_, n, title): &(wire::KubeShare, Vec<Option<f64>>, String)| {
            (
                -n[2].unwrap_or(-1.0),
                -n[1].filter(|r| *r != 0.0).unwrap_or(0.0),
                title.clone(),
            )
        };
        rows.sort_by(|a, b| {
            let (x, y) = (k(a), k(b));
            x.0.total_cmp(&y.0)
                .then(x.1.total_cmp(&y.1))
                .then(x.2.cmp(&y.2))
        });
        rows.into_iter().map(|(r, ..)| r).collect::<Vec<_>>()
    };
    let ns_rows = tally
        .namespaces
        .iter()
        .map(|(ns, v)| share_row(ns, ns, ns_numbers(v), &ns_columns))
        .collect();
    let mut node_rows: Vec<(String, String, Option<f64>, Option<f64>)> = read
        .nodes
        .iter()
        .flatten()
        .map(|(n, cpu, mem)| (n.clone(), n.clone(), *cpu, *mem))
        .collect();
    if tally.nodes.iter().any(|(n, _)| n.is_empty()) {
        node_rows.push((String::new(), say("kube.unscheduled", &[]), None, None));
    }
    let empty = Tally::blank(metrics);
    let node_shares = node_rows
        .iter()
        .map(|(name, title, cpu, mem)| {
            let v = tally
                .nodes
                .iter()
                .find(|(n, _)| n == name)
                .map_or(&empty, |(_, v)| v);
            let numbers = vec![
                Some(v.pods as f64),
                Some(v.cpu_requests),
                v.cpu_used,
                v.cpu_limits,
                *cpu,
                Some(v.memory_requests),
                v.memory_used,
                v.memory_limits,
                *mem,
            ];
            share_row(name, title, numbers, &node_columns)
        })
        .collect();
    wire::KubeSummary {
        cpu: Some(kube_use(
            "CPU",
            t.cpu_requests,
            t.cpu_used,
            t.cpu_limits,
            alloc_cpu,
            false,
        )),
        memory: Some(kube_use(
            "Memory",
            t.memory_requests,
            t.memory_used,
            t.memory_limits,
            alloc_mem,
            true,
        )),
        metrics: Some(metrics),
        pods: Some(t.pods.into()),
        sorted_by: Some(3.into()),
        shown: Some(KUBE_SHARES_SHOWN.into()),
        namespace_columns: Some(ns_columns),
        namespaces: Some(busiest(ns_rows)),
        node_columns: Some(node_columns),
        nodes: Some(busiest(node_shares)),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things() {
        assert_eq!(kube_resource("Ingress"), "ingresses");
        assert_eq!(kube_resource("NetworkPolicy"), "networkpolicies");
        assert_eq!(kube_resource("Gateway"), "gateways");
        assert_eq!(col_title("ScaleTargetKind"), "Scale Target Kind");
        assert_eq!(col_title("READY"), "Ready");
        assert_eq!(col_title("Up-to-date"), "Up-to-date");
        assert_eq!(kube_quantity(Some(&json!("250m"))), Some(0.25));
        assert_eq!(kube_quantity(Some(&json!("1Ki"))), Some(1024.0));
        assert_eq!(fmt_bytes(Some(134217728.0)), "128.0MiB");
        let steps = kube_jsonpath(r#".status.conditions[?(@.type=="Ready")].status"#).unwrap();
        let o = json!({"status": {"conditions": [{"type": "A", "status": "x"}, {"type": "Ready", "status": "True"}]}});
        assert_eq!(jsonpath_find(&o, &steps).unwrap(), vec![json!("True")]);
        let refs = kube_yaml_refs(
            "metadata:\n  name: a\n  namespace: shop\nspec:\n  nodeName: node-1\n",
            Some("shop"),
        );
        assert_eq!(
            refs[0],
            (
                2,
                13,
                4,
                ("Namespace".into(), "shop".into(), Some("shop".into()))
            )
        );
        assert_eq!(refs[1], (4, 12, 6, ("Node".into(), "node-1".into(), None)));
    }
}
