//! The clusters this host's kubeconfig reaches, read for a head elsewhere:
//! each kind's objects, an object's YAML, what controls an object, a pod deleted,
//! objects applied, a pod's log as it is, a command run in a pod, the whole stack's CPU and memory with its history
//! (kube); a pod's log followed, a kind's list watched and the kubeconfig's contexts as they change (kube_follow).
//! Secrets' values are never read, and kubectl is only ever given the arguments these build.

pub(crate) mod kubeconfig;
mod kubedata;
mod pod;
mod py;

use std::{
    collections::{HashMap, VecDeque},
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use self::{
    kubeconfig::{self as lk, KErr, KubeContext},
    kubedata::{self as kd, Mctx, Page},
};
use crate::{
    deps,
    hostops::Failure,
    jsonfields::Said,
    server::{Host, Sender},
    state::{now, os_text},
    wording::say,
};

const BATCH: Duration = Duration::from_millis(100);
const WATCH_S: f64 = 1.0;
const HISTORY_S: f64 = 30.0 * 60.0;
const IDLE_S: f64 = 24.0 * 60.0 * 60.0;
const BACKOFF_S: f64 = 5.0 * 60.0;

/// How many contexts the kubeconfig names (deps' kube_contexts probe), None for none.
pub(crate) fn context_count() -> Option<i64> {
    let n = lk::kube_contexts()
        .iter()
        .filter(|c| !c.cluster_only)
        .count() as i64;
    (n > 0).then_some(n)
}

/// What's kept of a cluster let go of: its context went from the kubeconfig, or its server changed (KUBE_FORGET).
fn forget(name: &str, server: &str) {
    CUSTOM
        .lock()
        .unwrap()
        .retain(|k, _| k.0.as_deref() != Some(name));
    HISTORY
        .lock()
        .unwrap()
        .remove(&(name.to_string(), server.to_string()));
}

fn kube_failure(e: KErr) -> Failure {
    Failure(e.last)
}

/// A request's text field, if it's there and not empty.
fn given(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|s| !s.is_empty())
}

/// What a kube request (or a kube_follow) says it's for: its context (and server), page or definition, object.
#[derive(Clone, Default)]
struct Asked {
    context: Option<String>,
    server: Option<String>,
    page: Option<String>,
    crd: Option<String>,
}

impl Asked {
    fn of(m: &wire::Kube) -> Asked {
        Asked {
            context: m.context.clone(),
            server: m.server.clone(),
            page: m.page.clone(),
            crd: m.crd.clone(),
        }
    }

    fn of_follow(m: &wire::KubeFollow) -> Asked {
        Asked {
            context: m.context.clone(),
            server: m.server.clone(),
            page: m.page.clone(),
            crd: m.crd.clone(),
        }
    }

    /// The context it's for: its name, with the server the head knows it by when it says one.
    fn key(&self) -> (Option<&str>, Option<&str>) {
        (self.context.as_deref(), self.server.as_deref())
    }
}

// ---------------------------------------------------------------- pages
type CustomKey = (Option<String>, String);
static CUSTOM: LazyLock<Mutex<HashMap<CustomKey, Arc<Page>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The page a request is for: a kind the view lists, by its resource, or a custom resource by its definition.
fn page(msg: &Asked) -> Result<Arc<Page>, KErr> {
    let key = msg.page.as_deref();
    if let Some(p) = key.and_then(kd::page_of) {
        return Ok(p);
    }
    let Some(name) = given(&msg.crd).or(key.filter(|k| !k.is_empty())) else {
        return Err(KErr::expected("a kind's page, or a definition"));
    };
    let context = msg.context.clone();
    let ck = (context.clone(), name.to_string());
    if let Some(p) = CUSTOM.lock().unwrap().get(&ck) {
        return Ok(p.clone());
    }
    let got = lk::kube_get_opt(
        context.as_deref().unwrap_or_default(),
        &[
            Some("customresourcedefinitions"),
            Some(name),
            Some("-o"),
            Some("json"),
        ],
        30.0,
    );
    let text = if context.is_none() {
        return Err(KErr::uncaught("missing kube context"));
    } else {
        got?
    };
    let crd = lk::loads(if text.is_empty() { "{}" } else { &text })?;
    let p = kd::kube_custom_page(&crd);
    CUSTOM.lock().unwrap().insert(ck, p.clone());
    Ok(p)
}

fn page_json(p: &Page, served: bool) -> wire::KubePage {
    wire::KubePage {
        title: p.title.clone(),
        resource: p.resource.clone(),
        crd: Some(p.crd.clone()),
        namespaced: Some(p.namespaced),
        served: Some(served),
        optional: Some(p.known),
        source: Some(p.source.to_owned()),
    }
}

/// The rows of a page's objects (any kind's, as kubectl gives them: free form).
fn rows(
    page: &Page,
    items: &[Value],
    ctx: &Mctx,
    columns: &[Arc<kd::Column>],
) -> Vec<wire::KubeRow> {
    let mut out = Vec::new();
    for row in kd::kube_rows(items, ctx, columns) {
        let raw = row.raw;
        let owner = kd::kube_controller(raw);
        let meta = kd::km(raw);
        let field = |o: Option<&Value>, k: &str| {
            o.and_then(|o| kd::get(o, k))
                .filter(|v| py::truthy(v))
                .map(py::str_of)
                .unwrap_or_default()
        };
        let tones: Vec<String> = columns
            .iter()
            .zip(&row.texts)
            .map(|(c, t)| {
                if c.kind == Some("status") {
                    kd::kube_cell_tone(c, t).unwrap_or("").into()
                } else {
                    String::new()
                }
            })
            .collect();
        let tips: Vec<String> = columns
            .iter()
            .zip(&row.keys)
            .map(|(c, k)| {
                if c.kind == Some("age") && py::is_num(k) {
                    py::full_time(ctx.now - py::f(k))
                } else {
                    String::new()
                }
            })
            .collect();
        let containers: Vec<wire::KubeContainer> = if page.resource == "pods" {
            pod::Pod::of(raw)
                .containers(ctx.now)
                .into_iter()
                .map(|(name, look, words, init)| wire::KubeContainer {
                    name,
                    look: Some(look.to_owned()),
                    words: Some(words),
                    init: Some(init),
                })
                .collect()
        } else {
            vec![]
        };
        let annotations = kd::get(meta, "annotations").filter(|a| py::truthy(a));
        out.push(wire::KubeRow {
            cells: Some(row.texts),
            keys: Some(row.keys),
            tones: Some(tones),
            tips: Some(tips),
            name: row.name,
            namespace: Some(row.namespace),
            uid: Some(kd::kube_uid(raw).text()),
            version: Some(field(Some(meta), "resourceVersion")),
            owner_kind: Some(field(owner, "kind")),
            owner_name: Some(field(owner, "name")),
            containers: Some(containers),
            default: Some(field(
                annotations,
                "kubectl.kubernetes.io/default-container",
            )),
        });
    }
    out
}

/// Whether a page's CPU and memory could be read (None: it shows none).
fn metrics(page: &Page, ctx: &Mctx) -> Option<bool> {
    if page.resource == "pods" {
        Some(ctx.metrics.is_some())
    } else if page.resource == "nodes" {
        Some(ctx.node_metrics.is_some())
    } else {
        None
    }
}

/// The kubeconfig's contexts (contexts: those read, else read now), and where it is.
fn contexts(contexts: Option<&[KubeContext]>) -> (Vec<wire::KubeContext>, String) {
    let all;
    let cs = match contexts {
        Some(c) => c,
        None => {
            all = lk::kube_contexts();
            &all
        }
    };
    let listed = cs
        .iter()
        .filter(|c| !c.cluster_only)
        .map(|c| wire::KubeContext {
            name: c.name.clone(),
            server: Some(c.server.clone().unwrap_or_default()),
            current: Some(c.current),
            local: Some(lk::kube_local(c.server.as_deref())),
        })
        .collect();
    let paths: Vec<String> = lk::kubeconfig_paths().iter().map(|p| crate::lookup::tilde(p)).collect();
    let place = if paths.is_empty() {
        say("kube.no_kubeconfig", &[])
    } else {
        paths.join(", ")
    };
    (listed, place)
}

fn diagnosed(d: kd::Diagnosis, said: &str) -> wire::KubeFault {
    wire::KubeFault {
        title: d.title,
        why: Some(d.why),
        fix: Some(d.fix),
        said: Some(said.to_owned()),
    }
}

fn fault(said: &str, context: &str) -> wire::KubeFault {
    let signin = kd::kube_signin(context);
    diagnosed(kd::kube_diagnose(said, Some(&signin)), said)
}

/// A read that failed: the context gone from the kubeconfig (removed), or why the cluster can't be read (fault).
fn failed(e: &KErr, context: &str) -> wire::KubeReply {
    if e.removed {
        wire::KubeReply {
            removed: Some(true),
            ..Default::default()
        }
    } else {
        wire::KubeReply {
            fault: Some(fault(&e.said, context)),
            ..Default::default()
        }
    }
}

/// kubectl get namespaces -o json: the namespaces' names.
#[derive(Default, Deserialize)]
struct Namespaces {
    #[serde(default)]
    items: Vec<NamedItem>,
}

#[derive(Default, Deserialize)]
struct NamedItem {
    #[serde(default)]
    metadata: NamedMeta,
}

#[derive(Default, Deserialize)]
struct NamedMeta {
    #[serde(default)]
    name: Option<Said>,
}

fn connect(context: &str) -> wire::KubeReply {
    let resources = match kd::kube_api_resources(context) {
        Ok(r) => r,
        Err(e) if e.is_kube => return failed(&e, context),
        Err(e) => return failed(&e, context),
    };
    let spaces: Vec<String> = (|| {
        let text = lk::kube_get(context, &["namespaces", "-o", "json"]).ok()?;
        let got: Namespaces =
            serde_json::from_str(if text.is_empty() { "{}" } else { &text }).ok()?;
        let mut names: Vec<String> = got
            .items
            .into_iter()
            .map(|n| n.metadata.name.map(|n| n.0).unwrap_or_default())
            .collect();
        names.sort();
        Some(names)
    })()
    .unwrap_or_default();
    let nodes =
        lk::kube_get(context, &["nodes", "-o", "name"]).map_or(0, |t| t.split_whitespace().count());
    let sections: Vec<wire::KubeSection> = kd::KUBE_SECTIONS
        .iter()
        .map(|(title, pages)| {
            let pages: Vec<wire::KubePage> = pages
                .iter()
                .map(|p| {
                    let served = p.source == "summary"
                        || p.api.is_empty()
                        || resources.contains(&p.api)
                        || resources.contains(&p.resource);
                    page_json(p, served)
                })
                .collect();
            wire::KubeSection {
                title: (*title).to_owned(),
                icon: Some(kd::section_icon(title).to_owned()),
                pages: Some(pages),
            }
        })
        .collect();
    wire::KubeReply {
        sections: Some(sections),
        namespaces: Some(spaces.into_iter().filter(|s| !s.is_empty()).collect()),
        nodes: Some((nodes as i64).into()),
        ..Default::default()
    }
}

fn list(msg: &wire::Kube, context: &str) -> Result<wire::KubeReply, KErr> {
    let asked = Asked::of(msg);
    let page = page(&asked)?;
    let items = match kd::kube_list(context, &page, msg.selector.as_deref()) {
        Ok(items) => items,
        Err(e) if e.caught() => return Ok(failed(&e, context)),
        Err(e) => return Err(e),
    };
    let columns = kd::kube_page_columns(context, &page, &items);
    let ctx = kd::kube_metrics_ctx(context, &page);
    let custom = given(&msg.crd).is_some() && msg.page.as_deref().and_then(kd::page_of).is_none();
    Ok(wire::KubeReply {
        columns: Some(columns.iter().map(column_json).collect()),
        rows: Some(rows(&page, &items, &ctx, &columns)),
        metrics: Some(metrics(&page, &ctx)),
        page: custom.then(|| page_json(&page, true)),
        ..Default::default()
    })
}

fn column_json(c: &Arc<kd::Column>) -> wire::KubeColumn {
    wire::KubeColumn {
        title: c.title.clone(),
        kind: Some(c.kind.map(str::to_owned)),
    }
}

// ---------------------------------------------------------------- Home's history
type Entry5 = [Option<String>; 5];
/// A sample's numbers by namespace: [cpu requested, cpu used, memory requested, memory used].
type Kept = Vec<(String, [Option<f64>; 4])>;

fn entry_of(c: &KubeContext) -> Entry5 {
    [
        c.cluster.clone(),
        c.user.clone(),
        c.namespace.clone(),
        c.server.clone(),
        Some(c.kubeconfig.clone()),
    ]
}

struct Reading {
    done: Mutex<Option<Result<Arc<kd::SummaryRead>, KErr>>>,
    cv: Condvar,
}

struct History {
    id: u64,
    entry: Entry5,
    began: f64,
    asked: f64,
    next: f64,
    fails: u32,
    fault: Option<KErr>,
    reading: Option<Arc<Reading>>,
    read: Option<(f64, Arc<kd::SummaryRead>)>,
    samples: VecDeque<(f64, Kept)>,
}

type HKey = (String, String);
static HISTORY: LazyLock<Mutex<HashMap<HKey, History>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static SAMPLER: AtomicBool = AtomicBool::new(false);
static IDS: AtomicU64 = AtomicU64::new(1);

fn new_history(c: &KubeContext, now: f64) -> History {
    History {
        id: IDS.fetch_add(1, Ordering::Relaxed),
        entry: entry_of(c),
        began: now,
        asked: now,
        next: now,
        fails: 0,
        fault: None,
        reading: None,
        read: None,
        samples: VecDeque::new(),
    }
}

fn renewed(h: &mut History, c: Option<&KubeContext>, now: f64) {
    if let Some(c) = c
        && entry_of(c) != h.entry
    {
        h.entry = entry_of(c);
        h.fails = 0;
        h.fault = None;
        h.next = now;
    }
}

/// Read a cluster's totals for its history (kubectl: not under the lock) and keep what it needs of them. One read at
/// a time for a history: one asked for while another is under way waits for it and has what it had.
fn take(key: &HKey, id: u64) -> Result<Arc<kd::SummaryRead>, KErr> {
    let (run, mine) = {
        let mut map = HISTORY.lock().unwrap();
        match map.get_mut(key).filter(|h| h.id == id) {
            Some(h) => match &h.reading {
                Some(r) => (r.clone(), false),
                None => {
                    let r = Arc::new(Reading {
                        done: Mutex::new(None),
                        cv: Condvar::new(),
                    });
                    h.reading = Some(r.clone());
                    (r, true)
                }
            },
            None => (
                Arc::new(Reading {
                    done: Mutex::new(None),
                    cv: Condvar::new(),
                }),
                true,
            ),
        }
    };
    if mine {
        let got = kd::kube_summary_read(&key.0).map(Arc::new);
        let t = now();
        {
            let mut map = HISTORY.lock().unwrap();
            if let Some(h) = map.get_mut(key).filter(|h| h.id == id) {
                h.reading = None;
                match &got {
                    Err(e) => {
                        h.fails += 1;
                        h.fault = Some(e.clone());
                        h.next = t + BACKOFF_S
                            .min(kd::KUBE_REFRESH_S as f64 * 2f64.powi(h.fails as i32 - 1));
                    }
                    Ok(read) => {
                        let kept: Kept = kd::kube_tally(read, None)
                            .namespaces
                            .into_iter()
                            .map(|(ns, t)| (ns, kept_of(&t)))
                            .collect();
                        h.read = Some((t, read.clone()));
                        h.next = t + kd::KUBE_REFRESH_S as f64;
                        h.fails = 0;
                        h.fault = None;
                        h.samples.push_back((t, kept));
                        while h.samples.front().is_some_and(|s| t - s.0 > HISTORY_S) {
                            h.samples.pop_front();
                        }
                    }
                }
            }
        }
        *run.done.lock().unwrap() = Some(got.clone());
        run.cv.notify_all();
        return got;
    }
    let mut done = run.done.lock().unwrap();
    while done.is_none() {
        done = run.cv.wait(done).unwrap();
    }
    done.clone().unwrap()
}

/// A sample of each context Home has been read for every KUBE_REFRESH_S (further apart while it fails), till none is
/// left: one not read for IDLE_S is let go of, and one gone from the kubeconfig isn't read.
fn sampling() {
    loop {
        thread::sleep(Duration::from_secs(1));
        if !sample_due() {
            return;
        }
    }
}

fn sample_due() -> bool {
    let t = now();
    let free: Vec<(HKey, u64)> = {
        let mut map = HISTORY.lock().unwrap();
        map.retain(|_, h| t - h.asked <= IDLE_S);
        if map.is_empty() {
            SAMPLER.store(false, Ordering::SeqCst);
            return false;
        }
        map.iter()
            .filter(|(_, h)| h.reading.is_none())
            .map(|(k, h)| (k.clone(), h.id))
            .collect()
    };
    let contexts = if free.is_empty() {
        Arc::new(vec![])
    } else {
        lk::kube_contexts()
    };
    for (key, id) in free {
        if lk::kube_removed(Some(&key.0), Some(&key.1), Some(&contexts)) {
            continue;
        }
        let c = contexts.iter().find(|c| c.key() == key && !c.cluster_only);
        let due = {
            let mut map = HISTORY.lock().unwrap();
            match map.get_mut(&key).filter(|h| h.id == id) {
                Some(h) => {
                    renewed(h, c, t);
                    h.reading.is_none() && t >= h.next
                }
                None => false,
            }
        };
        if due {
            thread::Builder::new()
                .name("kube-home-sample".into())
                .spawn(move || {
                    if let Err(e) = take(&key, id)
                        && !e.caught()
                    {
                        eprintln!("kube-home-history: {}: {}", key.0, e.last);
                    }
                })
                .ok();
        }
    }
    true
}

fn kept_of(t: &kd::Tally) -> [Option<f64>; 4] {
    [
        Some(t.cpu_requests),
        t.cpu_used,
        Some(t.memory_requests),
        t.memory_used,
    ]
}

fn sample(when: f64, kept: &Kept, namespaces: Option<&[String]>) -> wire::KubeSample {
    let rows: Vec<&[Option<f64>; 4]> = match namespaces {
        None => kept.iter().map(|(_, r)| r).collect(),
        Some(nss) => nss
            .iter()
            .filter_map(|ns| kept.iter().find(|(k, _)| k == ns).map(|(_, r)| r))
            .collect(),
    };
    let add = |i: usize| {
        let vals: Vec<f64> = rows.iter().filter_map(|r| r[i]).collect();
        (!vals.is_empty()).then(|| vals.iter().sum::<f64>())
    };
    let num = crate::state::number;
    wire::KubeSample {
        at: Some(num(when)),
        cpu_requests: Some(num(add(0).unwrap_or(0.0))),
        cpu_used: Some(add(1).map(num)),
        memory_requests: Some(num(add(2).unwrap_or(0.0))),
        memory_used: Some(add(3).map(num)),
    }
}

/// Home: the stack's CPU and memory in the namespaces asked for, and how they went.
fn summary(msg: &wire::Kube, context: &str) -> wire::KubeReply {
    let namespaces = msg.namespaces.clone();
    let since = msg.since.as_ref().and_then(|s| s.as_f64());
    let fresh = msg.fresh == Some(true);
    let all = lk::kube_contexts();
    let c = all.iter().find(|c| c.name == context && !c.cluster_only);
    let key = c.map(KubeContext::key);
    let t = now();
    let (id, read, waiting) = {
        let mut map = HISTORY.lock().unwrap();
        let h = match &key {
            Some(k) => {
                if !map.contains_key(k) {
                    map.insert(k.clone(), new_history(c.unwrap(), t));
                } else {
                    let h = map.get_mut(k).unwrap();
                    h.asked = t;
                    renewed(h, c, t);
                }
                map.get(k)
            }
            None => None,
        };
        let read = h
            .and_then(|h| h.read.as_ref())
            .filter(|(when, _)| !fresh && t - when < kd::KUBE_REFRESH_S as f64 / 2.0)
            .map(|(_, r)| r.clone());
        let waiting = h
            .filter(|h| !fresh && h.fails > 0 && t < h.next)
            .and_then(|h| h.fault.clone());
        let id = h.map(|h| h.id);
        if h.is_some() && !SAMPLER.swap(true, Ordering::SeqCst) {
            thread::Builder::new()
                .name("kube-home-history".into())
                .spawn(sampling)
                .ok();
        }
        (id, read, waiting)
    };
    let got = match (waiting, read) {
        (Some(e), _) => Err(e),
        (None, Some(r)) => Ok(r),
        (None, None) => match (&key, id) {
            (Some(k), Some(id)) => take(k, id),
            _ => kd::kube_summary_read(context).map(Arc::new),
        },
    };
    let read = match got {
        Ok(r) => r,
        Err(e) => return failed(&e, context),
    };
    let (samples, began) = {
        let map = HISTORY.lock().unwrap();
        match key
            .as_ref()
            .and_then(|k| map.get(k))
            .filter(|h| Some(h.id) == id)
        {
            Some(h) => (h.samples.iter().cloned().collect::<Vec<_>>(), h.began),
            None => (vec![], t),
        }
    };
    let ns = namespaces.as_deref();
    let history = samples
        .iter()
        .filter(|(when, _)| since.is_none_or(|s| *when > s))
        .map(|(when, kept)| sample(*when, kept, ns))
        .collect();
    let summary = wire::KubeSummary {
        history: Some(history),
        every: Some((kd::KUBE_REFRESH_S as i64).into()),
        minutes: Some(((HISTORY_S / 60.0) as i64).into()),
        began: Some(crate::state::number(began)),
        ..kd::kube_summary(&read, ns)
    };
    wire::KubeReply {
        summary: Some(summary),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- an object's YAML, its owner; acting
/// A secret's (from kube_list's secrets source): its keys, and its type.
#[derive(Default, Deserialize)]
struct SecretSeen {
    #[serde(default)]
    keys: Option<Vec<Said>>,
    #[serde(rename = "type", default)]
    kind: Option<Said>,
}

fn yaml(msg: &wire::Kube, context: &str) -> Result<wire::KubeReply, KErr> {
    let page = page(&Asked::of(msg))?;
    let namespace = given(&msg.namespace).unwrap_or("");
    let name = msg.name.as_deref();
    let reply = |text: String, file: &str, refs: Vec<wire::KubeRef>| wire::KubeReply {
        text: Some(text),
        file: Some(file.to_owned()),
        refs: Some(refs),
        ..Default::default()
    };
    if page.source == "secrets" || page.source == "helm" {
        // (the secrets' and Helm releases' listings: objects of their own, free form as kube_list gives them)
        let items = kd::kube_list(context, &page, None)?;
        let pick = |o: &Value| {
            let meta = kd::km(o);
            let n = kd::get(meta, "name")
                .filter(|v| py::truthy(v))
                .or(kd::get(o, "name"));
            let ns = kd::get(meta, "namespace")
                .filter(|v| py::truthy(v))
                .or(kd::get(o, "namespace").filter(|v| py::truthy(v)))
                .map(py::str_of)
                .unwrap_or_default();
            n.and_then(Value::as_str) == name && ns == namespace
        };
        let item = items.iter().find(|o| pick(o)).cloned().unwrap_or(json!({}));
        if page.source == "secrets" {
            let seen: SecretSeen = serde_json::from_value(item).unwrap_or_default();
            let keys: Vec<String> = seen.keys.into_iter().flatten().map(|k| k.0).collect();
            let kind = seen.kind.map(|k| k.0).unwrap_or_default();
            let text = kd::kube_secret_yaml(namespace, name.unwrap_or("None"), &kind, &keys);
            return Ok(reply(text, "secret.yaml", vec![]));
        }
        return Ok(reply(
            serde_json::to_string_pretty(&item).unwrap_or_default(),
            "release.json",
            vec![],
        ));
    }
    let mut args = vec![Some(page.resource.as_str()), name, Some("-o"), Some("yaml")];
    if !namespace.is_empty() {
        args.extend([Some("-n"), Some(namespace)]);
    }
    match lk::kube_get_opt(context, &args, 30.0) {
        Ok(text) => {
            let refs = kd::kube_yaml_refs(&text, Some(namespace).filter(|n| !n.is_empty()))
                .into_iter()
                .map(|(line, col, n, (k, nm, ns))| wire::KubeRef {
                    line: (line as i64).into(),
                    column: Some((col as i64).into()),
                    length: Some((n as i64).into()),
                    kind: Some(k),
                    name: Some(nm),
                    namespace: Some(ns.unwrap_or_default()),
                })
                .collect();
            Ok(reply(text, "object.yaml", refs))
        }
        Err(e) if e.is_kube => {
            if e.removed {
                return Ok(wire::KubeReply {
                    removed: Some(true),
                    ..Default::default()
                });
            }
            let d = kd::kube_diagnose(&e.said, None);
            Ok(reply(
                format!("# {}: {}\n", d.title, d.why),
                "object.yaml",
                vec![],
            ))
        }
        Err(e) => Err(e),
    }
}

fn owner(msg: &wire::Kube, context: &str) -> Result<wire::KubeReply, KErr> {
    let (mut kind, mut name) = (msg.kind.clone(), msg.name.clone());
    let namespace = msg.namespace.as_deref();
    for _ in 0..3 {
        let Some(resource) = kind.as_deref().and_then(kd::kube_climb) else {
            break;
        };
        let got = lk::kube_get_opt(
            context,
            &[
                Some(resource),
                name.as_deref(),
                Some("-n"),
                namespace,
                Some("-o"),
                Some("json"),
            ],
            30.0,
        )
        .and_then(|t| lk::loads(&t));
        let o = match got {
            Ok(o) => o,
            Err(e) if e.caught() => break,
            Err(e) => return Err(e),
        };
        let Some(up) = kd::kube_controller(&o) else {
            break;
        };
        let (k, n) = (kd::get(up, "kind"), kd::get(up, "name"));
        let (Some(k), Some(n)) = (k.filter(|k| py::truthy(k)), n.filter(|n| py::truthy(n))) else {
            break;
        };
        (kind, name) = (Some(py::str_of(k)), Some(py::str_of(n)));
    }
    let Some(kind) = kind else {
        return Err(KErr::uncaught("missing resource kind"));
    };
    let resource = kd::kube_climb(&kind).map_or_else(|| kd::kube_resource(&kind), str::to_owned);
    Ok(wire::KubeReply {
        kind: Some(kind),
        name,
        resource: Some(resource),
        ..Default::default()
    })
}

fn applied(msg: &wire::Kube, context: &str) -> Result<wire::KubeReply, KErr> {
    let Some(manifest) = msg.manifest.as_deref().filter(|m| !py::strip(m).is_empty()) else {
        return Err(KErr::expected("kube's apply needs a manifest"));
    };
    let mut args = lk::kube_target(context, msg.server.as_deref());
    args.extend(["apply", "-f", "-"].map(String::from));
    if let Some(ns) = given(&msg.namespace) {
        args.extend(["-n".to_string(), ns.to_string()]);
    }
    let said = lk::kube_run("kubectl", &args, 120.0, Some(manifest))?;
    Ok(wire::KubeReply {
        said: Some(py::strip(&said).to_owned()),
        ..Default::default()
    })
}

fn log(msg: &wire::Kube, context: &str) -> Result<wire::KubeReply, KErr> {
    let namespace = given(&msg.namespace).unwrap_or("");
    let (Some(name), false) = (given(&msg.name), namespace.is_empty()) else {
        return Err(KErr::expected(
            "kube's logs needs a pod's namespace and name",
        ));
    };
    let tail = msg
        .tail
        .as_ref()
        .and_then(|t| t.as_i64())
        .filter(|t| *t > 0)
        .unwrap_or(kd::KUBE_LOG_TAIL);
    let mut args = lk::kube_target(context, msg.server.as_deref());
    args.extend([
        "logs".into(),
        format!("--tail={tail}"),
        "-n".into(),
        namespace.into(),
        name.into(),
    ]);
    if let Some(c) = given(&msg.container) {
        args.extend(["-c".into(), c.into()]);
    }
    if msg.previous == Some(true) {
        args.push("--previous".into());
    }
    let text = lk::kube_run("kubectl", &args, 60.0, None)?;
    Ok(wire::KubeReply {
        text: Some(text),
        ..Default::default()
    })
}

fn exec(msg: &wire::Kube, context: &str) -> Result<wire::KubeReply, KErr> {
    let namespace = given(&msg.namespace).unwrap_or("");
    let (Some(name), false) = (given(&msg.name), namespace.is_empty()) else {
        return Err(KErr::expected(
            "kube's exec needs a pod's namespace and name",
        ));
    };
    let Some(command) = msg.command.clone().filter(|c| !c.is_empty()) else {
        return Err(KErr::expected("kube's exec needs a command: its argv"));
    };
    let mut argv = vec![lk::kube_tool("kubectl")];
    argv.extend(lk::kube_target(context, msg.server.as_deref()));
    argv.extend(["exec".into(), "-n".into(), namespace.into(), name.into()]);
    if let Some(c) = given(&msg.container) {
        argv.extend(["-c".into(), c.into()]);
    }
    argv.push("--".into());
    argv.extend(command);
    let ran = crate::hostdocker::run_command(&argv, msg.timeout.as_ref().and_then(|t| t.as_f64()));
    Ok(wire::KubeReply {
        text: Some(ran.text),
        status: Some(ran.status.into()),
        ..Default::default()
    })
}

/// The first name in a request that kubectl would take for an option (one that starts with -), or None.
fn unsafe_arg(fields: &[(&'static str, &Option<String>)]) -> Option<&'static str> {
    fields
        .iter()
        .find(|(_, v)| v.as_deref().is_some_and(|v| v.starts_with('-')))
        .map(|(k, _)| *k)
}

fn kube_unsafe(m: &wire::Kube) -> Option<&'static str> {
    unsafe_arg(&[
        ("context", &m.context),
        ("namespace", &m.namespace),
        ("name", &m.name),
        ("container", &m.container),
        ("kind", &m.kind),
        ("page", &m.page),
        ("crd", &m.crd),
        ("selector", &m.selector),
    ])
}

fn follow_unsafe(m: &wire::KubeFollow) -> Option<&'static str> {
    unsafe_arg(&[
        ("context", &m.context),
        ("namespace", &m.namespace),
        ("pod", &m.pod),
        ("container", &m.container),
        ("page", &m.page),
        ("crd", &m.crd),
    ])
}

/// kube's answer to a request (but its req).
pub(crate) fn answer(_host: &Host, msg: &wire::Kube) -> Result<wire::KubeReply, Failure> {
    use wire::KubeWhat as What;
    let what = msg
        .what
        .and_then(|w| serde_json::to_string(&w).ok())
        .map(|w| w.trim_matches('"').to_owned());
    let reply = |r: wire::KubeReply| wire::KubeReply {
        what: what.clone(),
        ..r
    };
    let error = |e: String| {
        reply(wire::KubeReply {
            error: Some(e),
            ..Default::default()
        })
    };
    if let Some(bad) = kube_unsafe(msg) {
        return Ok(error(format!("{bad} can't start with -")));
    }
    if let Some(missing) = deps::missing("kubectl") {
        return Ok(reply(wire::KubeReply {
            missing: Some(missing),
            ..Default::default()
        }));
    }
    let got: Result<Option<wire::KubeReply>, KErr> = (|| {
        if msg.what == Some(What::Contexts) {
            let (contexts, place) = contexts(None);
            return Ok(Some(wire::KubeReply {
                contexts: Some(contexts),
                r#where: Some(place),
                ..Default::default()
            }));
        }
        let Some(context) = given(&msg.context) else {
            return Ok(Some(wire::KubeReply {
                error: Some("kube needs a context".into()),
                ..Default::default()
            }));
        };
        let asked = Asked::of(msg);
        let (name, server) = asked.key();
        if lk::kube_removed(name, server, None) {
            return Ok(Some(wire::KubeReply {
                removed: Some(true),
                ..Default::default()
            }));
        }
        Ok(Some(match msg.what {
            Some(What::Check) => wire::KubeReply::default(),
            Some(What::Connect) => connect(context),
            Some(What::List) => list(msg, context)?,
            Some(What::Yaml) => yaml(msg, context)?,
            Some(What::Owner) => owner(msg, context)?,
            Some(What::Summary) => summary(msg, context),
            Some(What::Delete) => {
                let said = kd::kube_delete(
                    context,
                    msg.namespace.as_deref(),
                    msg.name.as_deref(),
                    msg.force == Some(true),
                    msg.server.as_deref(),
                )?;
                wire::KubeReply {
                    said: Some(said),
                    ..Default::default()
                }
            }
            Some(What::Apply) => applied(msg, context)?,
            Some(What::Logs) => log(msg, context)?,
            Some(What::Exec) => exec(msg, context)?,
            _ => return Ok(None),
        }))
    })();
    match got {
        Ok(Some(fields)) => Ok(reply(fields)),
        Ok(None) => {
            Ok(error("kube takes contexts, check, connect, list, yaml, owner, summary, delete, apply, logs or exec".into()))
        }
        Err(e) if e.caught() => {
            if e.removed {
                Ok(reply(wire::KubeReply { removed: Some(true), ..Default::default() }))
            } else {
                Ok(error(e.last))
            }
        }
        Err(e) => Err(kube_failure(e)),
    }
}

// ---------------------------------------------------------------- following
/// A kubectl a follow runs: its pid while it runs (None once it's been waited for), to stop it from elsewhere.
#[derive(Clone, Default)]
struct Proc(Arc<Mutex<Option<u32>>>);

impl Proc {
    fn terminate(&self) {
        if let Some(pid) = *self.0.lock().unwrap() {
            crate::platform::terminate_pid(pid);
        }
    }
    /// Stopped: terminated, killed if it lingers 3 s.
    fn stop(&self) {
        self.terminate();
        let me = self.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(3));
            if let Some(pid) = *me.0.lock().unwrap() {
                crate::platform::kill_pid(pid);
            }
        });
    }
    fn wait(&self, child: &mut Child) -> i64 {
        let status = loop {
            if let Ok(Some(s)) = child.try_wait() {
                break s;
            }
            thread::sleep(Duration::from_millis(10));
        };
        // (try_wait reaped it: the pid cleared at once after)
        *self.0.lock().unwrap() = None;
        i64::from(crate::platform::exit_code(status).unwrap_or(0))
    }
}

/// While a follow runs: its kubectl stopped once its context goes from the kubeconfig.
struct Gone {
    removed: Arc<AtomicBool>,
    unwatch: Option<Box<dyn FnOnce() + Send>>,
}

impl Gone {
    fn new(name: Option<&str>, server: Option<&str>, proc: Proc) -> Self {
        let removed = Arc::new(AtomicBool::new(false));
        let (r, name, server) = (
            removed.clone(),
            name.map(str::to_owned),
            server.map(str::to_owned),
        );
        let unwatch = lk::kube_contexts_watch(move |contexts| {
            if lk::kube_removed(name.as_deref(), server.as_deref(), Some(contexts)) {
                r.store(true, Ordering::SeqCst);
                proc.terminate();
            }
        });
        Gone {
            removed,
            unwatch: Some(Box::new(unwatch)),
        }
    }
    fn is(&self) -> bool {
        self.removed.load(Ordering::SeqCst)
    }
}

impl Drop for Gone {
    fn drop(&mut self) {
        if let Some(u) = self.unwatch.take() {
            u();
        }
    }
}

/// A follow's req.
type Req = Option<Option<baude_wire::Integer>>;

/// How a follow ended, besides its code: what it said, why the cluster can't be read, or that its context went.
enum Ended {
    Said(String),
    Removed,
}

fn end(req: &Req, code: i64, with: Option<Ended>) -> Value {
    let mut out = wire::KubeEnd {
        req: req.clone(),
        code: Some(code.into()),
        ..Default::default()
    };
    match with {
        Some(Ended::Said(said)) => out.said = Some(said),
        Some(Ended::Removed) => out.removed = Some(true),
        None => {}
    }
    crate::state::encode(out)
}

fn key_error(k: &str) -> KErr {
    KErr::uncaught(format!("missing field {k:?}"))
}

fn need<'a>(v: &'a Option<String>, k: &str) -> Result<&'a str, KErr> {
    v.as_deref().ok_or_else(|| key_error(k))
}

/// kubectl with args, its stdout piped (stderr into it too, with merge; else piped).
fn start(
    args: &[String],
    merge: bool,
    proc: &Proc,
    tx: &Sender,
) -> std::io::Result<(Child, Box<dyn Read + Send>)> {
    let mut cmd = Command::new(lk::kube_tool("kubectl"));
    cmd.args(args).stdin(Stdio::null());
    let (child, out): (Child, Box<dyn Read + Send>) = if merge {
        let (reader, writer) = std::io::pipe()?;
        cmd.stdout(writer.try_clone()?).stderr(writer);
        let child = cmd.spawn().map_err(|e| {
            std::io::Error::new(
                e.kind(),
                os_text(&e, Some(&PathBuf::from(lk::kube_tool("kubectl")))),
            )
        })?;
        drop(cmd);
        (child, Box::new(reader))
    } else {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            std::io::Error::new(
                e.kind(),
                os_text(&e, Some(&PathBuf::from(lk::kube_tool("kubectl")))),
            )
        })?;
        let out = child.stdout.take().unwrap();
        (child, Box::new(out))
    };
    *proc.0.lock().unwrap() = Some(child.id());
    if tx.is_closed() {
        proc.terminate();
    }
    Ok((child, out))
}

/// What a reader writes, in chunks over a channel till it ends.
fn chunks(mut r: Box<dyn Read + Send>) -> mpsc::Receiver<Vec<u8>> {
    let (ctx, crx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = vec![0u8; 65536];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if ctx.send(buf[..n].to_vec()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    crx
}

fn logs(tx: &Sender, req: &Req, msg: &wire::KubeFollow) -> Result<(), KErr> {
    let previous = msg.previous == Some(true);
    let context = need(&msg.context, "context")?;
    let mut args = lk::kube_target(context, msg.server.as_deref());
    args.extend([
        "logs".to_string(),
        if previous { "--previous" } else { "-f" }.to_string(),
        format!("--tail={}", kd::KUBE_LOG_TAIL),
        "-n".into(),
        need(&msg.namespace, "namespace")?.into(),
        need(&msg.pod, "pod")?.into(),
        "-c".into(),
        need(&msg.container, "container")?.into(),
    ]);
    let proc = Proc::default();
    let asked = Asked::of_follow(msg);
    let (name, server) = asked.key();
    let gone = Gone::new(name, server, proc.clone());
    let mut code = 0;
    for again in [true, false] {
        let (mut child, out) = match start(&args, true, &proc, tx) {
            Ok(got) => got,
            Err(e) => {
                let _ = tx.send(end(req, 1, Some(Ended::Said(e.to_string()))));
                return Ok(());
            }
        };
        let held;
        (code, held) = log_lines(tx, req, &mut child, out, &proc);
        if again && code != 0 && held.as_deref().is_some_and(lk::kube_config_broken) && !gone.is() {
            thread::sleep(Duration::from_millis(300));
            continue;
        }
        if let Some(held) = held.filter(|h| !h.is_empty()) {
            let _ = tx.send(crate::state::encode(wire::KubeText {
                req: req.clone(),
                text: Some(held),
                ..Default::default()
            }));
        }
        break;
    }
    if gone.is() || code != 0 && lk::kube_removed(name, server, None) {
        let _ = tx.send(end(
            req,
            if code != 0 { code } else { 1 },
            Some(Ended::Removed),
        ));
    } else {
        let _ = tx.send(end(req, code, None));
    }
    Ok(())
}

/// A log's lines sent as kubectl writes them, BATCH's worth at a time, till it ends: its exit code, and what it wrote
/// if it ended within its first second (held back, unsent); None if that was sent.
fn log_lines(
    tx: &Sender,
    req: &Req,
    child: &mut Child,
    out: Box<dyn Read + Send>,
    proc: &Proc,
) -> (i64, Option<String>) {
    let crx = chunks(out);
    let mut decode = py::Utf8Stream::default();
    let began = Instant::now();
    let mut held = Some(String::new());
    let mut stopped = false;
    loop {
        let deadline = Instant::now() + BATCH;
        let (mut text, mut finished) = (String::new(), false);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match crx.recv_timeout(left) {
                Ok(chunk) => text.push_str(&decode.decode(&chunk)),
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if tx.is_closed() && !stopped {
            stopped = true;
            proc.stop();
        }
        if let Some(h) = held.as_mut() {
            h.push_str(&text);
            if finished {
                break;
            }
            if began.elapsed() < Duration::from_secs(1) {
                continue;
            }
            text = held.take().unwrap();
        }
        if !text.is_empty() {
            let _ = tx.send(crate::state::encode(wire::KubeText {
                req: req.clone(),
                text: Some(text),
                ..Default::default()
            }));
        }
        if finished {
            break;
        }
    }
    (proc.wait(child), held)
}

/// A watch's events put in objects (any kind's, free form), by uid (one the same version is no change): whether any
/// was.
fn apply_events(objects: &mut Map<String, Value>, events: &[lk::WatchEvent]) -> bool {
    let mut changed = false;
    for event in events {
        let o = Some(&event.object)
            .filter(|o| py::truthy(o))
            .cloned()
            .unwrap_or(json!({}));
        let kind = event.kind.as_ref().map_or("", |k| k.0.as_str());
        if !matches!(kind, "ADDED" | "MODIFIED" | "DELETED") || !o.is_object() {
            continue;
        }
        let key = kd::kube_uid(&o).key();
        if kind == "DELETED" {
            changed |= objects.shift_remove(&key).is_some();
            continue;
        }
        let version = |x: &Value| {
            kd::km(x)
                .get("resourceVersion")
                .cloned()
                .unwrap_or(Value::Null)
        };
        let differs = match objects.get(&key) {
            None => true,
            Some(have) if py::truthy(&version(&o)) => !py::eq(&version(&o), &version(have)),
            Some(have) => !py::eq(&o, have),
        };
        if differs {
            objects.insert(key, o);
            changed = true;
        }
    }
    changed
}

struct WatchState {
    ctx: Mctx,
    metrics_at: Instant,
    fresh: bool,
}

fn watch(tx: &Sender, req: &Req, msg: &wire::KubeFollow) -> Result<(), KErr> {
    let proc = Proc::default();
    let asked = Asked::of_follow(msg);
    let (name, server) = asked.key();
    let gone = Gone::new(name, server, proc.clone());
    watching(tx, req, &asked, &gone, &proc)
}

/// A kind's list watched (kubectl get --watch), its rows sent as they change; till the connection goes, or the
/// context goes from the kubeconfig (kube_end, removed).
fn watching(tx: &Sender, req: &Req, msg: &Asked, gone: &Gone, proc: &Proc) -> Result<(), KErr> {
    let context = need(&msg.context, "context")?.to_string();
    let page = page(msg)?;
    if page.source != "kubectl" {
        let _ = tx.send(end(
            req,
            1,
            Some(Ended::Said("that kind isn't watched".into())),
        ));
        return Ok(());
    }
    let (name, server) = msg.key();
    let removed = |code: i64| {
        if gone.is() || code != 0 && lk::kube_removed(name, server, None) {
            let _ = tx.send(end(
                req,
                if code != 0 { code } else { 1 },
                Some(Ended::Removed),
            ));
            return true;
        }
        false
    };
    let state = Arc::new(Mutex::new(WatchState {
        ctx: kd::kube_metrics_ctx(&context, &page),
        metrics_at: Instant::now(),
        fresh: false,
    }));
    let mut objects: Map<String, Value> = Map::new();
    let (mut fails, mut broken) = (0, 0);
    let send = |objects: &Map<String, Value>, note: &str| {
        let items: Vec<Value> = objects.values().cloned().collect();
        let columns = kd::kube_page_columns(&context, &page, &items);
        let mut ctx = state.lock().unwrap().ctx.clone();
        ctx.now = now();
        let _ = tx.send(crate::state::encode(wire::KubeRows {
            req: req.clone(),
            rows: Some(rows(&page, &items, &ctx, &columns)),
            metrics: Some(metrics(&page, &ctx)),
            note: Some(note.to_owned()),
            ..Default::default()
        }));
    };
    let mut args = vec![
        "--context".to_string(),
        context.clone(),
        "get".into(),
        page.resource.clone(),
    ];
    if page.namespaced {
        args.push("--all-namespaces".into());
    }
    args.extend(["--watch", "--output-watch-events", "-o", "json"].map(String::from));
    while !tx.is_closed() {
        let mut seen = 0usize;
        let (said, code): (String, i64);
        if let Some(fault) = lk::kube_fault("kubectl") {
            (code, said) = (1, fault);
        } else {
            match start(&args, false, proc, tx) {
                Err(e) => (code, said) = (1, e.to_string()),
                Ok((mut child, out)) => {
                    let mut err_pipe = child.stderr.take();
                    let err = thread::spawn(move || {
                        let mut b = Vec::new();
                        if let Some(e) = err_pipe.as_mut() {
                            let _ = e.read_to_end(&mut b);
                        }
                        b
                    });
                    let crx = chunks(out);
                    let mut decode = py::Utf8Stream::default();
                    let (mut buf, mut changed, mut sent) = (String::new(), false, Instant::now());
                    loop {
                        match crx.recv_timeout(Duration::from_millis(250)) {
                            Ok(chunk) => {
                                let (events, rest) =
                                    lk::kube_watch_events(&(buf.clone() + &decode.decode(&chunk)));
                                buf = rest;
                                seen += events.len();
                                changed |= apply_events(&mut objects, &events);
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                        let refresh_due = {
                            let mut s = state.lock().unwrap();
                            if std::mem::take(&mut s.fresh) {
                                changed = true;
                                false
                            } else if s.metrics_at.elapsed().as_secs() >= kd::KUBE_REFRESH_S {
                                s.metrics_at = Instant::now();
                                true
                            } else {
                                false
                            }
                        };
                        if refresh_due {
                            let (state, context, page) =
                                (state.clone(), context.clone(), page.clone());
                            thread::Builder::new()
                                .name("kube-metrics".into())
                                .spawn(move || {
                                    let ctx = kd::kube_metrics_ctx(&context, &page);
                                    let mut s = state.lock().unwrap();
                                    (s.ctx, s.metrics_at, s.fresh) = (ctx, Instant::now(), true);
                                })
                                .ok();
                        }
                        if changed && sent.elapsed().as_secs_f64() >= WATCH_S {
                            send(&objects, "");
                            (changed, sent) = (false, Instant::now());
                        }
                        if tx.is_closed() {
                            proc.stop();
                            break;
                        }
                    }
                    if changed {
                        send(&objects, "");
                    }
                    let err = err.join().unwrap_or_default();
                    said = py::strip(&String::from_utf8_lossy(&err)).to_string();
                    code = proc.wait(&mut child);
                }
            }
        }
        if tx.is_closed() || removed(code) {
            return Ok(());
        }
        if code != 0 && seen == 0 && broken < lk::KUBE_BROKEN_TRIES && lk::kube_config_broken(&said)
        {
            broken += 1;
            thread::sleep(Duration::from_millis(300));
            continue;
        }
        if seen > 0 {
            fails = 0;
            broken = 0;
        }
        if code != 0 && seen == 0 {
            fails += 1;
            if fails >= 3 {
                let why = if said.is_empty() {
                    say("kube.kubectl_exited", &[("code", json!(code))])
                } else {
                    py::lower(&kd::kube_diagnose(&said, None).title)
                };
                let note = say(
                    "kube.cant_watch",
                    &[
                        ("kind", json!(py::lower(&page.title))),
                        ("why", json!(why)),
                        ("seconds", json!(kd::KUBE_REFRESH_S)),
                    ],
                );
                while !tx.is_closed() {
                    if let Ok(items) = kd::kube_list(&context, &page, None) {
                        objects.clear();
                        for o in items {
                            objects.insert(kd::kube_uid(&o).key(), o);
                        }
                        state.lock().unwrap().ctx = kd::kube_metrics_ctx(&context, &page);
                        send(&objects, &note);
                    }
                    if removed(0) {
                        return Ok(());
                    }
                    for _ in 0..kd::KUBE_REFRESH_S * 4 {
                        if tx.is_closed() {
                            return Ok(());
                        }
                        thread::sleep(Duration::from_millis(250));
                    }
                }
                return Ok(());
            }
        }
        let pause = if code != 0 && seen == 0 { 20 } else { 4 };
        for _ in 0..pause {
            if tx.is_closed() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
    Ok(())
}

/// The kubeconfig's contexts, sent as the follow starts and again each time they change, till the connection goes.
fn follow_contexts(tx: &Sender, req: &Req) {
    let changed = Arc::new((Mutex::new(false), Condvar::new()));
    let c = changed.clone();
    let unwatch = lk::kube_contexts_watch(move |_| {
        *c.0.lock().unwrap() = true;
        c.1.notify_all();
    });
    let send_contexts = |(contexts, place): (Vec<wire::KubeContext>, String)| {
        let msg = wire::KubeContexts {
            req: req.clone(),
            contexts: Some(contexts),
            r#where: Some(place),
            ..Default::default()
        };
        let _ = tx.send(crate::state::encode(msg));
    };
    send_contexts(contexts(None));
    while !tx.is_closed() {
        let flag = changed.0.lock().unwrap();
        let (mut flag, _) = changed
            .1
            .wait_timeout_while(flag, Duration::from_secs(1), |f| !*f)
            .unwrap();
        if std::mem::take(&mut *flag) {
            drop(flag);
            send_contexts(contexts(None));
        }
    }
    unwatch();
}

/// kube_follow: a pod's log followed, or a kind's list watched, on this connection till it closes. Blocking.
pub(crate) fn follow(_host: &Host, msg: &wire::KubeFollow, tx: &Sender) {
    use wire::KubeFollowWhat as What;
    let req: Req = Some(msg.req.clone().flatten());
    if let Some(bad) = follow_unsafe(msg) {
        let _ = tx.send(end(
            &req,
            1,
            Some(Ended::Said(format!("{bad} can't start with -"))),
        ));
        return;
    }
    let asked = Asked::of_follow(msg);
    let (name, server) = asked.key();
    let got = match msg.what {
        Some(What::Contexts) => {
            follow_contexts(tx, &req);
            Ok(())
        }
        Some(What::Logs | What::Watch) if lk::kube_removed(name, server, None) => {
            let _ = tx.send(end(&req, 1, Some(Ended::Removed)));
            Ok(())
        }
        Some(What::Logs) => logs(tx, &req, msg),
        Some(What::Watch) => watch(tx, &req, msg),
        None => {
            let _ = tx.send(crate::state::encode(wire::Error {
                req: req.clone(),
                error: "kube_follow takes contexts, logs or watch".into(),
                ..Default::default()
            }));
            Ok(())
        }
    };
    if let Err(e) = got {
        if !e.caught() {
            eprintln!("kube-follow: {}", e.last);
            return;
        }
        let _ = tx.send(end(&req, 1, Some(Ended::Said(e.last))));
    }
}

#[cfg(test)]
mod pinned {
    use super::*;

    /// Objects of many kinds, as kubectl get -o json gives them.
    fn objects() -> Vec<Value> {
        serde_json::from_value(json!([
            {"apiVersion": "v1", "kind": "Pod", "metadata": {"name": "web-1", "namespace": "shop", "uid": "u-pod-1",
                "resourceVersion": "101", "creationTimestamp": "2026-11-26T13:00:00Z",
                "annotations": {"kubectl.kubernetes.io/default-container": "web"},
                "ownerReferences": [{"kind": "ReplicaSet", "name": "web-abc", "controller": true}]},
             "spec": {"nodeName": "node-1", "containers": [{"name": "web", "image": "nginx",
                 "resources": {"requests": {"cpu": "250m", "memory": "64Mi"}, "limits": {"cpu": "1", "memory": "128Mi"}}}],
                 "initContainers": [{"name": "init", "image": "busybox"}]},
             "status": {"phase": "Running", "podIP": "10.0.0.5", "qosClass": "Burstable",
                 "conditions": [{"type": "Ready", "status": "True"}],
                 "initContainerStatuses": [{"name": "init", "ready": false, "restartCount": 0,
                     "state": {"terminated": {"exitCode": 0, "reason": "Completed"}}}],
                 "containerStatuses": [{"name": "web", "ready": true, "restartCount": 3,
                     "lastState": {"terminated": {"finishedAt": "2026-12-09T09:00:00Z", "reason": "OOMKilled"}},
                     "state": {"running": {"startedAt": "2026-11-26T13:00:05Z"}}}]}},
            {"apiVersion": "v1", "kind": "Pod", "metadata": {"name": "job-x", "namespace": "batch", "uid": "u-pod-2",
                "creationTimestamp": "2026-12-09T09:58:00Z", "deletionTimestamp": "2026-12-09T10:00:00Z"},
             "spec": {"containers": [{"name": "c"}]},
             "status": {"phase": "Pending", "containerStatuses": [{"name": "c", "ready": false, "restartCount": 0,
                 "state": {"waiting": {"reason": "CrashLoopBackOff", "message": "back-off"}}}]}},
            {"apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": "web", "namespace": "shop", "uid": "u-dep",
                "creationTimestamp": "2026-10-01T00:00:00Z", "generation": 4},
             "spec": {"replicas": 3, "selector": {"matchLabels": {"app": "web"}},
                 "template": {"spec": {"containers": [{"name": "web", "image": "nginx:1"}]}}},
             "status": {"replicas": 3, "readyReplicas": 2, "updatedReplicas": 3, "availableReplicas": 2,
                 "conditions": [{"type": "Available", "status": "True"}, {"type": "Progressing", "status": "True"}]}},
            {"apiVersion": "v1", "kind": "Node", "metadata": {"name": "node-1", "uid": "u-node",
                "creationTimestamp": "2026-01-01T00:00:00Z",
                "labels": {"kubernetes.io/os": "linux", "node-role.kubernetes.io/control-plane": ""}},
             "spec": {"taints": [{"key": "a", "effect": "NoSchedule"}]},
             "status": {"capacity": {"cpu": "4", "memory": "8Gi", "pods": "110"},
                 "allocatable": {"cpu": "3800m", "memory": "7Gi"},
                 "addresses": [{"type": "InternalIP", "address": "192.168.1.2"}],
                 "nodeInfo": {"kubeletVersion": "v1.31.0", "osImage": "Debian", "containerRuntimeVersion": "containerd://1.7"},
                 "conditions": [{"type": "Ready", "status": "True"}, {"type": "MemoryPressure", "status": "False"}]}},
            {"apiVersion": "v1", "kind": "Service", "metadata": {"name": "web", "namespace": "shop", "uid": "u-svc",
                "creationTimestamp": "2026-10-01T00:00:00Z"},
             "spec": {"type": "LoadBalancer", "clusterIP": "10.96.0.10", "selector": {"app": "web"},
                 "ports": [{"port": 80, "targetPort": 8080, "protocol": "TCP", "nodePort": 30080}, {"port": 443, "name": "https"}]},
             "status": {"loadBalancer": {"ingress": [{"ip": "1.2.3.4"}, {"hostname": "lb.example"}]}}},
            {"apiVersion": "batch/v1", "kind": "Job", "metadata": {"name": "migrate", "namespace": "batch", "uid": "u-job",
                "creationTimestamp": "2026-12-09T08:00:00Z"},
             "spec": {"completions": 1, "parallelism": 1},
             "status": {"succeeded": 1, "startTime": "2026-12-09T08:00:00Z", "completionTime": "2026-12-09T08:05:30Z",
                 "conditions": [{"type": "Complete", "status": "True"}]}},
            {"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": "conf", "namespace": "shop", "uid": "u-cm",
                "creationTimestamp": "2026-10-01T00:00:00Z"}, "data": {"a": "1", "b": "2"}},
            {"apiVersion": "v1", "kind": "PersistentVolumeClaim", "metadata": {"name": "data", "namespace": "shop",
                "uid": "u-pvc"}, "spec": {"storageClassName": "standard", "accessModes": ["ReadWriteOnce"],
                "resources": {"requests": {"storage": "10Gi"}}}, "status": {"phase": "Bound", "capacity": {"storage": "10Gi"}}},
            {"apiVersion": "rbac.authorization.k8s.io/v1", "kind": "RoleBinding", "metadata": {"name": "rb", "namespace": "shop",
                "uid": "u-rb"}, "roleRef": {"kind": "Role", "name": "reader"},
             "subjects": [{"kind": "User", "name": "ann"}, {"kind": "ServiceAccount", "name": "sa", "namespace": "shop"}]},
            {"kind": "Weird", "metadata": null, "spec": 5, "status": "odd"},
            {"metadata": {"name": "bare"}}
        ]))
        .unwrap()
    }

    fn ctx() -> Mctx {
        let mut pods = HashMap::new();
        pods.insert(
            (Some("shop".to_owned()), Some("web-1".to_owned())),
            (0.12, 52428800.0),
        );
        let mut nodes = HashMap::new();
        nodes.insert(Some("node-1".to_owned()), (1.5, 4294967296.0));
        Mctx {
            now: 1_796_810_400.0,
            metrics: Some(Arc::new(pods)),
            node_metrics: Some(Arc::new(nodes)),
        }
    }

    /// What the view's builders make of recorded kubectl output, kept in hostkube_golden.json (written by the code
    /// before its typing, BaudeInternal#618) to be the same.
    fn golden() -> Value {
        let items = objects();
        let mut pages = Map::new();
        for (_, ps) in kd::KUBE_SECTIONS.iter() {
            for p in ps {
                if p.crd.is_some() {
                    continue;
                }
                let columns = p.columns.clone();
                pages.insert(
                    format!("{}:{}", p.source, p.resource),
                    json!({"page": page_json(p, true),
                        "columns": columns.iter().map(|c| json!({"title": c.title, "kind": c.kind})).collect::<Vec<_>>(),
                        "rows": rows(p, &items, &ctx(), &columns), "metrics": metrics(p, &ctx())}),
                );
            }
        }
        let crd = json!({"spec": {"group": "example.com", "scope": "Namespaced",
            "names": {"kind": "Widget", "plural": "widgets"},
            "versions": [{"name": "v1", "served": true, "additionalPrinterColumns": [
                {"name": "Size", "type": "integer", "jsonPath": ".spec.size"},
                {"name": "Phase", "type": "string", "jsonPath": ".status.phase"},
                {"name": "Ready", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"Ready\")].status"},
                {"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"},
                {"name": "Hidden", "type": "string", "jsonPath": ".spec.x", "priority": 1}]}]}});
        let custom = kd::kube_custom_page(&crd);
        let widgets: Vec<Value> = serde_json::from_value(json!([
            {"apiVersion": "example.com/v1", "kind": "Widget", "metadata": {"name": "w1", "namespace": "shop", "uid": "w-1",
                "creationTimestamp": "2026-12-01T00:00:00Z"}, "spec": {"size": 3},
             "status": {"phase": "Up", "conditions": [{"type": "Ready", "status": "True"}]}},
            {"apiVersion": "example.com/v1", "kind": "Widget", "metadata": {"name": "w2", "namespace": "shop", "uid": "w-2"}}
        ]))
        .unwrap();
        let printer = kd::printer_columns(custom.namespaced, &kd::crd_printer(&crd, Some("v1")));
        let custom_rows = rows(&custom, &widgets, &ctx(), &printer);
        let summary_pods = [
            "pod\tshop\tweb-1\tnode-1\t{\"cpu\":\"10m\"}",
            "init\tAlways\t{\"requests\":{\"cpu\":\"100m\",\"memory\":\"32Mi\"}}",
            "container\t\t{\"requests\":{\"cpu\":\"250m\",\"memory\":\"64Mi\"},\"limits\":{\"cpu\":\"1\",\"memory\":\"128Mi\"}}",
            "pod\tbatch\tjob-x\t\t",
            "container\t\t{}",
            "pod\tkube-system\tdns\tnode-1\t",
            "container\t\t{\"requests\":{\"cpu\":\"0.1\",\"memory\":\"70Mi\"}}",
        ]
        .join("\n");
        let mut metrics = HashMap::new();
        metrics.insert(
            (Some("shop".to_owned()), Some("web-1".to_owned())),
            (0.12, 52428800.0),
        );
        metrics.insert(
            (Some("kube-system".to_owned()), Some("dns".to_owned())),
            (0.003, 20000000.0),
        );
        let read = kd::SummaryRead {
            pods: kd::kube_summary_pods(&summary_pods),
            nodes: Some(vec![
                ("node-1".into(), Some(3.8), Some(7516192768.0)),
                ("node-2".into(), None, Some(1e9)),
            ]),
            metrics: Some(metrics),
        };
        let unmetered = kd::SummaryRead {
            pods: kd::kube_summary_pods(&summary_pods),
            nodes: None,
            metrics: None,
        };
        let kept: Kept = kd::kube_tally(&read, None)
            .namespaces
            .into_iter()
            .map(|(ns, t)| (ns, kept_of(&t)))
            .collect();
        let shop = ["shop".to_owned()];
        let summaries = json!([
            kd::kube_summary(&read, None),
            kd::kube_summary(&read, Some(&shop)),
            kd::kube_summary(&unmetered, None),
            sample(1_796_810_400.0, &kept, None),
            sample(1_796_810_400.0, &kept, Some(&shop)),
        ]);
        let stream = [
            r#"{"type":"ADDED","object":{"metadata":{"name":"a","namespace":"n","uid":"1","resourceVersion":"1"}}}"#,
            r#"{"type":"ADDED","object":{"metadata":{"name":"b","namespace":"n","uid":"2","resourceVersion":"1"}}}"#,
            r#"{"type":"MODIFIED","object":{"metadata":{"name":"a","namespace":"n","uid":"1","resourceVersion":"1"}}}"#,
            r#"{"type":"MODIFIED","object":{"metadata":{"name":"a","namespace":"n","uid":"1","resourceVersion":"2"}}}"#,
            r#"{"type":"DELETED","object":{"metadata":{"name":"b","namespace":"n","uid":"2"}}}"#,
            r#"{"type":"BOOKMARK","object":{}}"#,
            r#"{"type":"ADDED","object":{"metadata":{"name":"c"}}}"#,
            r#"{"type":"ADDED","object":{"metadata":{"na"#,
        ]
        .join("\n");
        let (events, rest) = lk::kube_watch_events(&stream);
        let mut watched = Map::new();
        let changes: Vec<bool> = events
            .chunks(2)
            .map(|e| apply_events(&mut watched, e))
            .collect();
        let faults: Vec<Value> = [
            "Unable to connect to the server: dial tcp 127.0.0.1:6443: connect: connection refused",
            "error: You must be logged in to the server (Unauthorized)",
            "Error from server (Forbidden): pods is forbidden: User \"x\" cannot list resource",
            "E1209 10:00:00.000000 1 memcache.go:265] couldn't get current server API group list: the server has asked for the client to provide credentials",
            "something odd",
        ]
        .iter()
        .map(|s| {
            let d = kd::kube_diagnose(s, None);
            json!({"title": d.title, "why": d.why, "fix": d.fix})
        })
        .collect();
        // (a request whose namespaces aren't all names isn't a Kube request now: the wire refuses it, as typed)
        let unsafe_args: Vec<Value> = [
            json!({"op": "kube", "context": "-x"}),
            json!({"op": "kube", "selector": "--all"}),
            json!({"op": "kube", "namespaces": ["a", 5]}),
            // (null namespaces: none, as the schema has it; the request names none)
            json!({"op": "kube", "name": "ok"}),
        ]
        .iter()
        .map(|m| match serde_json::from_value::<wire::Kube>(m.clone()) {
            Ok(m) => json!(kube_unsafe(&m)),
            Err(_) => json!("namespaces"),
        })
        .collect();
        // (each kind's own objects on its own page)
        let own: std::collections::BTreeMap<String, Vec<Value>> =
            serde_json::from_str(include_str!("hostkube_kinds.json")).unwrap();
        let kinds: Map<String, Value> = own
            .iter()
            .map(|(resource, items)| {
                let p = kd::page_of(resource).unwrap_or_else(|| panic!("no page {resource}"));
                (resource.clone(), json!(rows(&p, items, &ctx(), &p.columns)))
            })
            .collect();
        json!({"kinds": kinds, "pages": pages, "custom": {"page": page_json(&custom, true),
                "columns": printer.iter().map(|c| json!({"title": c.title, "kind": c.kind})).collect::<Vec<_>>(),
                "rows": custom_rows},
            "summaries": summaries, "watched": watched, "changes": changes, "rest": rest, "faults": faults,
            "unsafe": unsafe_args})
    }

    #[test]
    fn what_kubectl_says_comes_out_as_it_did() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostkube_golden.json");
        let got = golden();
        if std::env::var_os("GOLDEN_WRITE").is_some() {
            std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
        }
        let want: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        // (numbers by their value: 0 and 0.0 are one, as the view shows them)
        fn numbers(v: &Value) -> Value {
            match v {
                Value::Number(n) => json!(format!("{:.9e}", n.as_f64().unwrap_or(0.0))),
                Value::Array(a) => Value::Array(a.iter().map(numbers).collect()),
                Value::Object(o) => {
                    Value::Object(o.iter().map(|(k, v)| (k.clone(), numbers(v))).collect())
                }
                other => other.clone(),
            }
        }
        let (got, want) = (numbers(&got), numbers(&want));
        for (resource, v) in want["kinds"].as_object().unwrap() {
            assert_eq!(&got["kinds"][resource], v, "{resource}'s own");
        }
        for k in [
            "custom",
            "summaries",
            "watched",
            "changes",
            "rest",
            "faults",
            "unsafe",
        ] {
            assert_eq!(got[k], want[k], "{k}");
        }
        for (page, v) in want["pages"].as_object().unwrap() {
            assert_eq!(&got["pages"][page], v, "page {page}");
        }
        assert_eq!(
            got["pages"].as_object().unwrap().len(),
            want["pages"].as_object().unwrap().len()
        );
    }
}
