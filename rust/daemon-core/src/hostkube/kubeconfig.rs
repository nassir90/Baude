//! The kubeconfig as the host reads it itself, and kubectl run (lookupkube.py's part hostkube reaches): the files
//! kubectl would read and their contexts, clusters and current context, read line by line as Python reads them (no
//! YAML parser: a file caught half written is told by how it ends); the contexts kept per the files' stamp, and what's
//! kept of a cluster let go of as its context goes (forget); one thread watching the files for every watcher; whether
//! a context has gone; kubectl's arguments and runs, with BAUDE_KUBE_FAULT's injected failures; a watch's events.

use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Condvar, LazyLock, Mutex},
    thread,
    time::{Duration, Instant},
};

use regex::Regex;
use serde_json::Value;

use super::py;
use crate::{deps, procs, state::os_text};

/// A failure running or parsing kubectl/helm operations.
#[derive(Clone, Debug)]
pub(crate) struct KErr {
    pub caught: bool,
    pub is_kube: bool,
    pub last: String,
    pub said: String,
    pub removed: bool,
}

impl KErr {
    pub(crate) fn kube(last: String, said: String, removed: bool) -> Self {
        let said = if said.is_empty() { last.clone() } else { said };
        KErr {
            caught: true,
            is_kube: true,
            last,
            said,
            removed,
        }
    }
    pub(crate) fn expected(text: impl Into<String>) -> Self {
        let text = text.into();
        KErr {
            caught: true,
            is_kube: false,
            said: text.clone(),
            last: text,
            removed: false,
        }
    }
    pub(crate) fn uncaught(text: impl Into<String>) -> Self {
        let text = text.into();
        KErr {
            caught: false,
            is_kube: false,
            said: text.clone(),
            last: text,
            removed: false,
        }
    }
    /// Whether callers treat this as an expected runtime/input error.
    pub(crate) fn caught(&self) -> bool {
        self.caught
    }
}

/// kubectl's JSON: an object (any kind's, free form), or a list of them.
pub(crate) fn loads(text: &str) -> Result<Value, KErr> {
    serde_json::from_str(text).map_err(|e| KErr::expected(e.to_string()))
}

/// A kubeconfig context (kube_contexts' entry); a cluster no context names is one too (cluster_only).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KubeContext {
    pub name: String,
    pub cluster: Option<String>,
    pub namespace: Option<String>,
    pub user: Option<String>,
    pub server: Option<String>,
    pub kubeconfig: String,
    pub line: Option<usize>,
    pub current: bool,
    pub cluster_only: bool,
}

impl KubeContext {
    /// kube_key: its name and its cluster's server.
    pub(crate) fn key(&self) -> (String, String) {
        (self.name.clone(), self.server.clone().unwrap_or_default())
    }
}

static SCALAR_COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+#.*$").unwrap());

/// A YAML value as written, without a trailing comment or the quotes around it.
pub(crate) fn scalar(value: &str) -> String {
    let v = SCALAR_COMMENT.replace(py::strip(value), "").into_owned();
    let c: Vec<char> = v.chars().collect();
    if c.len() >= 2 && c[0] == c[c.len() - 1] && (c[0] == '"' || c[0] == '\'') {
        c[1..c.len() - 1].iter().collect()
    } else {
        v
    }
}

fn expanduser(p: &str) -> String {
    crate::state::expand(p).to_string_lossy().into_owned()
}

fn named() -> Vec<String> {
    match env::var("KUBECONFIG") {
        Ok(v) if !v.is_empty() => v
            .split(':')
            .filter(|p| !p.is_empty())
            .map(expanduser)
            .collect(),
        _ => vec![expanduser("~/.kube/config")],
    }
}

/// The kubeconfig files kubectl would read: $KUBECONFIG's, else ~/.kube/config (the ones that exist).
pub(crate) fn kubeconfig_paths() -> Vec<String> {
    named()
        .into_iter()
        .filter(|p| Path::new(p).is_file())
        .map(|p| fs::canonicalize(&p).map_or(p, |r| r.to_string_lossy().into_owned()))
        .collect()
}

type Stamp = Vec<(String, Option<(u64, u64, i128)>)>;

/// Each file kubectl would read, its inode, size and modification time (a stat each, nothing read).
fn stamp() -> Stamp {
    named()
        .into_iter()
        .map(|p| {
            let st = fs::metadata(&p).ok().map(|m| {
                (
                    crate::platform::file_dev_ino(&m).1,
                    m.len(),
                    crate::platform::mtime_ns(&m),
                )
            });
            (p, st)
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
struct Entry {
    name: Option<String>,
    line: Option<usize>,
    cluster: Option<String>,
    namespace: Option<String>,
    user: Option<String>,
    server: Option<String>,
}

impl Entry {
    fn set(&mut self, key: &str, value: String) {
        let slot = match key {
            "cluster" => &mut self.cluster,
            "namespace" => &mut self.namespace,
            "user" => &mut self.user,
            "server" => &mut self.server,
            _ => return,
        };
        if slot.is_none() {
            *slot = Some(value);
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Entries {
    contexts: Vec<Entry>,
    clusters: Vec<Entry>,
    current: Option<String>,
    partial: bool,
    unended: bool,
}

static ENTRY_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([\w-]+)\s*:\s*(.*)$").unwrap());
static USERINFO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"//[^/@\s]*@").unwrap());

fn indent(line: &str) -> usize {
    line.chars().count() - py::lstrip(line).chars().count()
}

/// kubeconfig_entries: a kubeconfig's contexts and clusters by name, and its current context. Only those keys are
/// read: certificates, keys, tokens and exec plugins never are (a server's user:password@ is dropped).
fn entries(path: &str) -> Entries {
    let mut out = Entries::default();
    let Ok(bytes) = fs::read(path) else {
        return out;
    };
    let text: String = String::from_utf8_lossy(&bytes)
        .chars()
        .take(2 * 1024 * 1024)
        .collect();
    const KEEP: [&str; 4] = ["cluster", "namespace", "user", "server"];
    if py::strip(&text).is_empty() {
        out.partial = true;
    } else if !text.ends_with('\n') && !py::rstrip(&text).ends_with('}') {
        out.unended = true;
    }
    if py::lstrip(&text).starts_with('{') {
        let Ok(doc) = serde_json::from_str::<Value>(&text) else {
            out.partial = true;
            return out;
        };
        for (section, inner) in [("contexts", Some("context")), ("clusters", Some("cluster"))] {
            for e in doc[section].as_array().into_iter().flatten() {
                let Some(name) = e["name"].as_str() else {
                    continue;
                };
                let mut entry = Entry {
                    name: Some(name.into()),
                    ..Default::default()
                };
                if let Some(body) = inner.and_then(|i| e[i].as_object()) {
                    for (k, v) in body {
                        if KEEP.contains(&k.as_str())
                            && let Some(v) = v.as_str()
                        {
                            entry.set(k, v.into());
                        }
                    }
                }
                if section == "contexts" {
                    &mut out.contexts
                } else {
                    &mut out.clusters
                }
                .push(entry);
            }
        }
        out.current = doc["current-context"].as_str().map(str::to_owned);
    } else {
        let lines = py::splitlines(&text);
        let (mut section, mut item, mut item_indent): (Option<&str>, Option<usize>, Option<usize>) =
            (None, None, None);
        let mut block: Option<usize> = None;
        for (i, line) in lines.iter().enumerate() {
            let n = i + 1;
            if py::strip(line).is_empty() || py::lstrip(line).starts_with('#') {
                continue;
            }
            let ind = indent(line);
            if block.is_some_and(|b| ind > b) {
                continue;
            }
            block = None;
            if ind == 0 && !line.starts_with('-') {
                let (key, value) = line.split_once(':').unwrap_or((line, ""));
                let key = py::strip(key);
                section = ["contexts", "clusters", "users"]
                    .into_iter()
                    .find(|s| *s == key);
                item = None;
                item_indent = None;
                if key == "current-context" {
                    out.current = Some(scalar(value)).filter(|v| !v.is_empty());
                }
                continue;
            }
            let Some(sec) = section else { continue };
            let (mut s, mut col) = (py::strip(line).to_owned(), ind);
            if s.starts_with('-') && item_indent.is_none_or(|ii| ind <= ii) {
                let entry = Entry {
                    line: Some(n),
                    ..Default::default()
                };
                let list = match sec {
                    "contexts" => &mut out.contexts,
                    "clusters" => &mut out.clusters,
                    _ => {
                        // (users: only their names are read, and nothing hostkube says needs them)
                        item = Some(usize::MAX);
                        item_indent = Some(ind);
                        s = py::strip(&s[1..]).to_owned();
                        let _ = (&s, col);
                        continue;
                    }
                };
                list.push(entry);
                item = Some(list.len() - 1);
                item_indent = Some(ind);
                s = py::strip(&s[1..]).to_owned();
                col = ind + 2;
            }
            let Some(it) = item else { continue };
            let Some(m) = ENTRY_KEY.captures(&s) else {
                continue;
            };
            let (key, raw) = (m.get(1).unwrap().as_str(), m.get(2).unwrap().as_str());
            if raw.is_empty() {
                continue;
            }
            let mut value = scalar(raw);
            if raw.starts_with('|') || raw.starts_with('>') {
                block = Some(col);
                if !(key == "name" || KEEP.contains(&key) && sec != "users") {
                    continue;
                }
                value = lines[n..]
                    .iter()
                    .take_while(|x| py::strip(x).is_empty() || indent(x) > col)
                    .filter(|x| !py::strip(x).is_empty())
                    .map(|x| py::strip(x))
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            if sec == "users" || it == usize::MAX {
                continue;
            }
            let list = if sec == "contexts" {
                &mut out.contexts
            } else {
                &mut out.clusters
            };
            let entry = &mut list[it];
            if key == "name" && col <= item_indent.unwrap_or(0) + 2 && entry.name.is_none() {
                entry.name = Some(value);
                entry.line = Some(n);
            } else if KEEP.contains(&key) {
                entry.set(key, value);
            }
        }
    }
    for c in &mut out.clusters {
        if let Some(s) = c.server.as_mut().filter(|s| !s.is_empty()) {
            *s = USERINFO.replace_all(s, "//").into_owned();
        }
    }
    out.contexts
        .retain(|e| e.name.as_deref().is_some_and(|n| !n.is_empty()));
    out.clusters
        .retain(|e| e.name.as_deref().is_some_and(|n| !n.is_empty()));
    out
}

struct Kept {
    contexts: HashMap<Stamp, Arc<Vec<KubeContext>>>,
    good: HashMap<String, Entries>,
}

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(|| {
    Mutex::new(Kept {
        contexts: HashMap::new(),
        good: HashMap::new(),
    })
});

fn changing(path: &str) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| {
            t.elapsed().map_or(false, |e| e.as_secs_f64() < 1.0) || t > std::time::SystemTime::now()
        })
        .unwrap_or(true)
}

fn kube_entries(path: &str, wait: bool) -> (Entries, bool) {
    let mut e = Entries::default();
    for i in 0..if wait { 10 } else { 1 } {
        if i > 0 {
            thread::sleep(Duration::from_millis(50));
        }
        e = entries(path);
        if (e.partial || e.unended) && changing(path) {
            continue;
        }
        KEPT.lock().unwrap().good.insert(path.into(), e.clone());
        return (e, true);
    }
    let good = KEPT.lock().unwrap().good.get(path).cloned();
    (good.unwrap_or(e), false)
}

/// Every kubeconfig context kubectl would see, with its cluster's server; the clusters no context names as contexts
/// of their own name too. Read again when a file changes, and again if one changed while it was read.
pub(crate) fn kube_contexts() -> Arc<Vec<KubeContext>> {
    let (mut out, mut key, mut whole) = (Vec::new(), Vec::new(), true);
    for _ in 0..5 {
        key = stamp();
        if let Some(got) = KEPT.lock().unwrap().contexts.get(&key) {
            return got.clone();
        }
        out = Vec::new();
        whole = true;
        let mut current: Option<String> = None;
        for p in kubeconfig_paths() {
            let (e, read) = kube_entries(&p, true);
            whole = whole && read;
            if current.as_deref().is_none_or(str::is_empty) {
                current = e.current.clone();
            }
            let servers: HashMap<&str, Option<&String>> = e
                .clusters
                .iter()
                .map(|c| (c.name.as_deref().unwrap_or_default(), c.server.as_ref()))
                .collect();
            for c in &e.contexts {
                out.push(KubeContext {
                    name: c.name.clone().unwrap_or_default(),
                    cluster: c.cluster.clone(),
                    namespace: c.namespace.clone(),
                    user: c.user.clone(),
                    server: c
                        .cluster
                        .as_deref()
                        .and_then(|cl| servers.get(cl).copied().flatten().cloned()),
                    kubeconfig: p.clone(),
                    line: c.line,
                    current: false,
                    cluster_only: false,
                });
            }
            let named: Vec<Option<&str>> =
                e.contexts.iter().map(|c| c.cluster.as_deref()).collect();
            for c in &e.clusters {
                if !named.contains(&c.name.as_deref()) {
                    out.push(KubeContext {
                        name: c.name.clone().unwrap_or_default(),
                        cluster: c.name.clone(),
                        namespace: None,
                        user: None,
                        server: c.server.clone(),
                        kubeconfig: p.clone(),
                        line: c.line,
                        current: false,
                        cluster_only: true,
                    });
                }
            }
        }
        for c in &mut out {
            c.current = current.as_deref() == Some(c.name.as_str());
        }
        if stamp() == key {
            break;
        }
    }
    let out = Arc::new(out);
    let mut before = None;
    {
        let mut kept = KEPT.lock().unwrap();
        if whole && stamp() == key {
            before = kept.contexts.values().next().cloned();
            kept.contexts.clear();
            kept.contexts.insert(key, out.clone());
        }
    }
    if let Some(before) = before {
        forget(&before, &out);
    }
    out
}

/// kube_contexts' list if the files haven't changed since it was read; else None.
pub(crate) fn kube_contexts_kept() -> Option<Arc<Vec<KubeContext>>> {
    let key = stamp();
    KEPT.lock().unwrap().contexts.get(&key).cloned()
}

static FORGET: LazyLock<Mutex<Vec<fn(&str, &str)>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// KUBE_FORGET: f(name, server) whenever a context goes from the kubeconfig or its server changes (what another
/// area keeps of a cluster let go of).
#[allow(dead_code)] // (for the areas that keep things per cluster)
pub(crate) fn on_forget(f: fn(&str, &str)) {
    FORGET.lock().unwrap().push(f);
}

fn forget(before: &[KubeContext], now: &[KubeContext]) {
    let keys: Vec<(String, String)> = now.iter().map(KubeContext::key).collect();
    let fns = FORGET.lock().unwrap().clone();
    for c in before.iter().filter(|c| !keys.contains(&c.key())) {
        let (name, server) = c.key();
        super::kubedata::forget(&name);
        super::forget(&name, &server);
        for f in &fns {
            f(&name, &server);
        }
    }
}

// ---- the watcher: the files looked at every POLL_S, on one thread for every watcher, while there's one
const POLL: Duration = Duration::from_secs(1);
pub(crate) const SETTLE: Duration = Duration::from_millis(300);
const SETTLE_MAX: Duration = Duration::from_millis(2500);

type Said = Vec<(String, Option<String>, bool, bool)>;
type WatchFn = Arc<dyn Fn(&[KubeContext]) + Send + Sync>;

struct Watchers {
    fns: HashMap<u64, (WatchFn, Option<Said>)>,
    next: u64,
    running: bool,
    woken: bool,
}

static WATCHERS: LazyLock<(Mutex<Watchers>, Condvar)> = LazyLock::new(|| {
    (
        Mutex::new(Watchers {
            fns: HashMap::new(),
            next: 0,
            running: false,
            woken: false,
        }),
        Condvar::new(),
    )
});

fn said(contexts: &[KubeContext]) -> Said {
    contexts
        .iter()
        .map(|c| (c.name.clone(), c.server.clone(), c.current, c.cluster_only))
        .collect()
}

/// fn(contexts) whenever the kubeconfig's contexts change (on the watcher's thread); a function that stops it.
pub(crate) fn kube_contexts_watch(
    f: impl Fn(&[KubeContext]) + Send + Sync + 'static,
) -> impl FnOnce() {
    let kept = kube_contexts_kept();
    let (lock, wake) = &*WATCHERS;
    let id = {
        let mut w = lock.lock().unwrap();
        let id = w.next;
        w.next += 1;
        w.fns.insert(id, (Arc::new(f), kept.map(|k| said(&k))));
        if !w.running {
            w.running = true;
            thread::Builder::new()
                .name("kubeconfig-watch".into())
                .spawn(run_watcher)
                .ok();
        }
        w.woken = true;
        id
    };
    wake.notify_all();
    move || {
        WATCHERS.0.lock().unwrap().fns.remove(&id);
    }
}

fn watched() -> bool {
    let mut w = WATCHERS.0.lock().unwrap();
    if w.fns.is_empty() {
        w.running = false;
        return false;
    }
    true
}

fn run_watcher() {
    let mut last: Option<Stamp> = None;
    while watched() {
        let mut now = stamp();
        if last.as_ref().is_some_and(|s| *s != now) {
            let settled = Instant::now() + SETTLE_MAX;
            while Instant::now() < settled {
                thread::sleep(SETTLE);
                if !watched() {
                    return;
                }
                let again = stamp();
                if again == now {
                    break;
                }
                now = again;
            }
        }
        let new = WATCHERS
            .0
            .lock()
            .unwrap()
            .fns
            .values()
            .any(|(_, k)| k.is_none());
        if last.as_ref() != Some(&now) || new {
            let contexts = kube_contexts();
            last = kube_contexts_kept().map(|_| now);
            let s = said(&contexts);
            let told: Vec<WatchFn> = {
                let mut w = WATCHERS.0.lock().unwrap();
                w.fns
                    .values_mut()
                    .filter(|(_, k)| k.as_ref() != Some(&s))
                    .map(|(f, k)| {
                        *k = Some(s.clone());
                        f.clone()
                    })
                    .collect()
            };
            for f in told {
                let c = contexts.clone();
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&c)));
            }
        }
        let (lock, wake) = &*WATCHERS;
        let w = lock.lock().unwrap();
        let (mut w, _) = wake.wait_timeout_while(w, POLL, |w| !w.woken).unwrap();
        w.woken = false;
    }
}

// ---- contexts and kubectl
/// Whether a cluster's API server is on this machine (urlsplit's hostname).
pub(crate) fn kube_local(server: Option<&str>) -> bool {
    let host = hostname(server.unwrap_or_default()).unwrap_or_default();
    matches!(
        host.as_str(),
        "localhost"
            | "127.0.0.1"
            | "0.0.0.0"
            | "::1"
            | "host.docker.internal"
            | "host.k3d.internal"
            | "kubernetes.docker.internal"
            | "host.minikube.internal"
    ) || host.ends_with(".localhost")
        || host.starts_with("127.")
}

/// urllib.parse.urlsplit(url).hostname.
fn hostname(url: &str) -> Option<String> {
    let mut rest = url;
    if let Some(i) = url.find(':') {
        let scheme = &url[..i];
        if !scheme.is_empty()
            && scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            rest = &url[i + 1..];
        }
    }
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let netloc = &rest[..end];
    let host = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = if let Some(h) = host.strip_prefix('[') {
        h.split(']').next().unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default()
    };
    (!host.is_empty()).then(|| host.to_lowercase())
}

/// Whether a context is no longer in the kubeconfig (by name; with server, a context of that name with another server
/// is gone too). In contexts if given, else as the files are now, looked at again after SETTLE (a file being written).
pub(crate) fn kube_removed(
    name: Option<&str>,
    server: Option<&str>,
    contexts: Option<&[KubeContext]>,
) -> bool {
    let gone = |cs: &[KubeContext]| {
        !cs.iter().any(|c| {
            !c.cluster_only
                && Some(c.name.as_str()) == name
                && server.is_none_or(|s| c.server.as_deref().unwrap_or_default() == s)
        })
    };
    let now;
    let cs = match contexts {
        Some(cs) => cs,
        None => {
            now = kube_contexts();
            &now
        }
    };
    if !gone(cs) {
        return false;
    }
    if contexts.is_some() {
        return true;
    }
    thread::sleep(SETTLE);
    gone(&kube_contexts())
}

/// kubectl or helm: $BAUDE_KUBECTL / $BAUDE_HELM, else the one on PATH.
pub(crate) fn kube_tool(name: &str) -> String {
    env::var(format!("BAUDE_{}", name.to_uppercase()))
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| deps::which(name).map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_else(|| name.into())
}

/// kubectl's arguments for a context's cluster (with the server the view knew it by).
pub(crate) fn kube_target(context: &str, server: Option<&str>) -> Vec<String> {
    let mut out = vec!["--context".to_string(), context.to_string()];
    if let Some(s) = server.filter(|s| !s.is_empty()) {
        out.push(format!("--server={s}"));
    }
    out
}

pub(crate) const KUBE_BROKEN_TRIES: u32 = 2;

static BROKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)error loading config file").unwrap());
static NO_CONTEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)context was not found for specified context|context "[^"]*" does not exist|no context exists with the name"#,
    )
    .unwrap()
});

/// Whether kubectl failed because it read a kubeconfig file half written.
pub(crate) fn kube_config_broken(said: &str) -> bool {
    BROKEN.is_match(said)
}

const AWS_FAIL: &str = "E1028 09:57:43.663194    9199 memcache.go:381] \"Couldn't get current server API group list\" err=\"Get \\\"https://ABCDEF12.gr7.eu-west-1.eks.amazonaws.com/api?timeout=32s\\\": getting credentials: exec: executable aws failed with exit code 255\"";
const AWS_END: &str = "Unable to connect to the server: getting credentials: exec: executable aws failed with exit code 255";

fn aws(first: &str) -> String {
    format!("{first}\n{AWS_FAIL}\n").repeat(5) + AWS_END
}

/// The failure BAUDE_KUBE_FAULT injects into kubectl (what it writes), or None.
pub(crate) fn kube_fault(tool: &str) -> Option<String> {
    let name = env::var("BAUDE_KUBE_FAULT")
        .ok()
        .filter(|n| !n.is_empty())?;
    if tool != "kubectl" {
        return None;
    }
    Some(match name.as_str() {
        "aws-sso-expired" => aws("aws: [ERROR]: Error when retrieving token from sso: Token has expired and refresh failed"),
        "aws-sso-invalid" => aws("aws: [ERROR]: The SSO session associated with this profile has expired or is otherwise invalid. To refresh this SSO session run aws sso login with the corresponding profile."),
        "aws-no-credentials" => aws("aws: [ERROR]: Unable to locate credentials. You can configure credentials by running \"aws configure\"."),
        "aws-profile-missing" => aws("aws: [ERROR]: The config profile (AcmeCoPU) could not be found"),
        "aws-not-installed" => "Unable to connect to the server: getting credentials: exec: executable aws not found\n\nIt looks like you are trying to use a client-go credential plugin that is not installed.\n\nTo learn more about this feature, consult the documentation available at:\n      https://kubernetes.io/docs/reference/access-authn-authz/authentication/#client-go-credential-plugins".into(),
        "gcloud-reauth" => "F1028 09:57:43.663194    9199 cred.go:145] print credential failed with error: Failed to retrieve access token:: failure while executing gcloud, with args [config config-helper --format=json]: exit status 1 (err: ERROR: (gcloud.config.config-helper) There was a problem refreshing your current auth tokens: Reauthentication failed. cannot prompt during non-interactive execution.\nPlease run:\n\n  $ gcloud auth login\n\nto obtain new credentials.\n)\nUnable to connect to the server: getting credentials: exec: executable gke-gcloud-auth-plugin failed with exit code 1".into(),
        "azure-expired" => "Error: failed to get token: expected an empty error but received: AzureCLICredential: ERROR: AADSTS700082: The refresh token has expired due to inactivity. Please run 'az login' to setup account.\nUnable to connect to the server: getting credentials: exec: executable kubelogin failed with exit code 1".into(),
        "unauthorized" => "E1028 09:57:43.663194    9199 memcache.go:265] \"Unhandled Error\" err=\"couldn't get current server API group list: the server has asked for the client to provide credentials\"\nerror: You must be logged in to the server (the server has asked for the client to provide credentials)".into(),
        "forbidden" => "Error from server (Forbidden): pods is forbidden: User \"arn:aws:sts::211326840684:assumed-role/ReadOnly/naza\" cannot list resource \"pods\" in API group \"\" at the cluster scope".into(),
        "x509" => "Unable to connect to the server: tls: failed to verify certificate: x509: certificate signed by unknown authority".into(),
        "refused" => "The connection to the server 127.0.0.1:6443 was refused - did you specify the right host or port?".into(),
        "unreachable" => "Unable to connect to the server: dial tcp: lookup ABCDEF12.gr7.eu-west-1.eks.amazonaws.com: no such host".into(),
        "timeout" => "Unable to connect to the server: dial tcp 10.0.12.4:443: i/o timeout".into(),
        other => format!("error: unknown BAUDE_KUBE_FAULT {other:?}"),
    })
}

fn last_line(text: &str) -> String {
    py::splitlines(text)
        .last()
        .copied()
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn argv(args: &[Option<&str>]) -> Result<Vec<String>, KErr> {
    args.iter()
        .map(|a| {
            a.map(str::to_owned)
                .ok_or_else(|| KErr::uncaught("missing command argument"))
        })
        .collect()
}

/// A kubectl or helm command's output; KubeError with what it wrote if it fails (removed, if its context has gone
/// from the kubeconfig). One that read a kubeconfig half written is run once more.
pub(crate) fn kube_run(
    tool: &str,
    args: &[String],
    timeout: f64,
    input: Option<&str>,
) -> Result<String, KErr> {
    let args: Vec<Option<&str>> = args.iter().map(|a| Some(a.as_str())).collect();
    kube_run_opt(tool, &args, timeout, input)
}

/// kube_run with an argv that may hold None (Python's TypeError once subprocess is reached, after the fault check).
pub(crate) fn kube_run_opt(
    tool: &str,
    args: &[Option<&str>],
    timeout: f64,
    input: Option<&str>,
) -> Result<String, KErr> {
    if let Some(fault) = kube_fault(tool)
        && args.first().is_none_or(|a| *a != Some("config"))
    {
        return Err(KErr::kube(last_line(&fault), fault, false));
    }
    let args = argv(args)?;
    let context = args
        .windows(2)
        .find(|w| w[0] == "--context" || w[0] == "--kube-context")
        .map(|w| w[1].clone());
    let program = kube_tool(tool);
    let mut again = true;
    loop {
        let mut cmd = Command::new(&program);
        cmd.args(&args);
        let got = procs::run(
            &mut cmd,
            input.map(str::as_bytes),
            Some(Duration::from_secs_f64(timeout)),
        );
        let p = match got {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut && e.raw_os_error().is_none() => {
                return Err(KErr::kube(format!("{tool}: {e}"), String::new(), false));
            }
            Err(e) => {
                return Err(KErr::kube(
                    format!("{tool}: {}", os_text(&e, Some(&PathBuf::from(&program)))),
                    String::new(),
                    false,
                ));
            }
        };
        let code = p.returncode();
        let decode = |b: &[u8]| crate::text::decode_text(b).map_err(KErr::expected);
        let (out, err) = (decode(&p.stdout)?, decode(&p.stderr)?);
        let said = if code != 0 {
            py::strip(if err.is_empty() { &out } else { &err }).to_string()
        } else {
            String::new()
        };
        let no_context = NO_CONTEXT.is_match(&said);
        let removed = code != 0
            && no_context
            && context
                .as_deref()
                .is_some_and(|c| kube_removed(Some(c), None, None));
        if again && code != 0 && !removed && (kube_config_broken(&said) || no_context) {
            again = false;
            thread::sleep(SETTLE);
            continue;
        }
        if code != 0 {
            let last = if said.is_empty() {
                format!("{tool} exited with {code}")
            } else {
                last_line(&said)
            };
            let removed = removed
                || context
                    .as_deref()
                    .is_some_and(|c| kube_removed(Some(c), None, None));
            return Err(KErr::kube(last, said, removed));
        }
        return Ok(out);
    }
}

/// kubectl get …, in a context.
pub(crate) fn kube_get(context: &str, args: &[&str]) -> Result<String, KErr> {
    kube_get_t(context, args, 30.0)
}

pub(crate) fn kube_get_t(context: &str, args: &[&str], timeout: f64) -> Result<String, KErr> {
    let args: Vec<Option<&str>> = args.iter().map(|a| Some(*a)).collect();
    kube_get_opt(context, &args, timeout)
}

/// kube_get with arguments that may be None (a TypeError, as Python's subprocess raises).
pub(crate) fn kube_get_opt(
    context: &str,
    args: &[Option<&str>],
    timeout: f64,
) -> Result<String, KErr> {
    let mut all = vec![Some("--context"), Some(context), Some("get")];
    all.extend_from_slice(args);
    kube_run_opt("kubectl", &all, timeout, None)
}

/// One of kubectl get --watch --output-watch-events' events: what happened, and to what.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct WatchEvent {
    #[serde(rename = "type", default)]
    pub kind: Option<crate::jsonfields::Said>,
    // (the object: any kind's, as kubectl gives it, free form)
    #[serde(default)]
    pub object: Value,
}

/// The watch events whole in what kubectl get --watch --output-watch-events -o json wrote so far, and what's left.
pub(crate) fn kube_watch_events(buf: &str) -> (Vec<WatchEvent>, String) {
    let mut events = Vec::new();
    let mut buf = buf;
    loop {
        buf = py::lstrip(buf);
        let mut stream =
            serde_json::Deserializer::from_str(buf).into_iter::<serde::de::IgnoredAny>();
        match stream.next() {
            Some(Ok(_)) => {
                let end = stream.byte_offset();
                let event: Option<WatchEvent> = serde_json::from_str(&buf[..end]).ok();
                buf = &buf[end..];
                if let Some(event) =
                    event.filter(|e| e.kind.as_ref().is_some_and(|k| !k.0.is_empty()))
                {
                    events.push(event);
                }
            }
            _ => return (events, buf.to_string()),
        }
    }
}

static RFC3339: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{4})-(\d{1,2})-(\d{1,2})T(\d{1,2}):(\d{1,2}):(\d{1,2})$").unwrap()
});

/// Seconds since an RFC 3339 time (2026-10-22T09:00:00Z), or None.
// (a field of any object's of kubectl's: any JSON, its text read)
pub(crate) fn kube_seconds(ts: Option<&Value>, now: f64) -> Option<f64> {
    let ts = ts.filter(|t| py::truthy(t))?;
    kube_seconds_at(Some(&py::str_of(ts)), now)
}

/// How long ago an RFC 3339 time (text) was, in seconds (0 for one to come); None for none or not one.
pub(crate) fn kube_seconds_at(ts: Option<&str>, now: f64) -> Option<f64> {
    let ts = ts.filter(|t| !t.is_empty())?;
    let text: String = ts.chars().take(19).collect();
    let m = RFC3339.captures(&text)?;
    let n = |i: usize| m[i].parse::<i64>().unwrap_or(-1);
    let (y, mo, d, h, mi, s) = (n(1), n(2), n(3), n(4), n(5), n(6));
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 61 {
        return None;
    }
    let date = jiff::civil::Date::new(y as i16, mo as i8, d as i8).ok()?;
    let days = date.since(jiff::civil::date(1970, 1, 1)).ok()?.get_days() as i64;
    let when = days * 86400 + h * 3600 + mi * 60 + s;
    Some((now - when as f64).max(0.0))
}

/// An age, closer the younger it is: 45s, 3m05s, 42m, 5h07m, then 3d.
pub(crate) fn kube_fmt_age(s: Option<f64>) -> String {
    s.map_or_else(String::new, crate::lookup::fmt_age)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_kubeconfig() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config");
        fs::write(
            &p,
            "apiVersion: v1\nclusters:\n- cluster:\n    server: https://u:p@k3d.local:6443\n    certificate-authority-data: x\n  name: k3d\n- cluster:\n    server: https://other\n  name: lonely\ncontexts:\n- context:\n    cluster: k3d\n    user: admin\n  name: dev\ncurrent-context: dev\nusers:\n- name: admin\n  user:\n    token: secret\n",
        )
        .unwrap();
        let e = entries(p.to_str().unwrap());
        assert_eq!(e.current.as_deref(), Some("dev"));
        assert_eq!(e.contexts[0].name.as_deref(), Some("dev"));
        assert_eq!(e.contexts[0].cluster.as_deref(), Some("k3d"));
        assert_eq!(
            e.clusters[0].server.as_deref(),
            Some("https://k3d.local:6443")
        );
        assert_eq!(e.clusters[1].name.as_deref(), Some("lonely"));
        assert!(!e.partial && !e.unended);
    }

    #[test]
    fn small_things() {
        assert!(kube_local(Some("https://127.0.0.1:6443")));
        assert!(kube_local(Some("https://[::1]:6443")));
        assert!(!kube_local(Some("https://k3d-dev.local:6443")));
        assert_eq!(kube_fmt_age(Some(185.0)), "3m05s");
        assert_eq!(
            kube_seconds(Some(&json!("1970-01-01T00:01:00Z")), 120.0),
            Some(60.0)
        );
        let (events, rest) =
            kube_watch_events("{\"type\": \"ADDED\", \"object\": {}}\n{\"type\": \"MOD");
        assert_eq!(events.len(), 1);
        assert_eq!(rest, "{\"type\": \"MOD");
        assert_eq!(scalar(" \"a b\" # c"), "a b");
    }

    #[test]
    fn a_replaced_context_does_not_inherit_the_previous_watch() {
        let mut context = KubeContext {
            name: "dev".into(), server: Some("https://original".into()), cluster: None,
            namespace: None, user: None, kubeconfig: String::new(), line: None,
            current: true, cluster_only: false,
        };
        let gone = |cs: &[KubeContext]| kube_removed(Some("dev"), Some("https://original"), Some(cs));
        assert!(!gone(std::slice::from_ref(&context)));
        assert!(gone(&[]));
        context.server = Some("https://replacement".into());
        assert!(gone(&[context]));
    }

}
