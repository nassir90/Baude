//! The clusters this host's kubeconfig reaches, read for a head elsewhere (baudelib/hostkube.py, with what it uses of
//! kubedata.py and lookupkube.py): each kind's objects, an object's YAML, what controls an object, a pod deleted,
//! objects applied, a pod's log as it is, a command run in a pod, the whole stack's CPU and memory with its history
//! (kube); a pod's log followed, a kind's list watched and the kubeconfig's contexts as they change (kube_follow).
//! Secrets' values are never read, and kubectl is only ever given the arguments these build.

mod kubeconfig;
mod kubedata;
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

use serde_json::{Map, Value, json};

use self::{
    kubeconfig::{self as lk, KErr, KubeContext},
    kubedata::{self as kd, Mctx, Page},
};
use crate::{
    deps,
    hostops::{Answer, Failure},
    server::{Host, Sender},
    state::{now, os_text},
    wording::say,
};

const BATCH: Duration = Duration::from_millis(100);
const WATCH_S: f64 = 1.0;
const HISTORY_S: f64 = 30.0 * 60.0;
const IDLE_S: f64 = 24.0 * 60.0 * 60.0;
const BACKOFF_S: f64 = 5.0 * 60.0;
const EXEC_S: f64 = 60.0;
const EXEC_MOST_S: f64 = 600.0;
const EXEC_BYTES: usize = 4 * 1024 * 1024;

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
    Failure::Typed(e.kind, e.last)
}

fn text<'a>(msg: &'a Value, k: &str) -> Option<&'a str> {
    msg.get(k).and_then(Value::as_str)
}

fn truthy_str<'a>(msg: &'a Value, k: &str) -> Option<&'a str> {
    text(msg, k).filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------- pages
type CustomKey = (Option<String>, String);
static CUSTOM: LazyLock<Mutex<HashMap<CustomKey, Arc<Page>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The page a request is for: a kind the view lists, by its resource, or a custom resource by its definition.
fn page(msg: &Value) -> Result<Arc<Page>, KErr> {
    let key = text(msg, "page");
    if let Some(p) = key.and_then(kd::page_of) {
        return Ok(p);
    }
    let Some(name) = truthy_str(msg, "crd").or(key.filter(|k| !k.is_empty())) else {
        return Err(KErr::of("ValueError", "a kind's page, or a definition"));
    };
    let context = text(msg, "context").map(str::to_owned);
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
    // (a context of None: Python's argv holds None, a TypeError)
    let text = if context.is_none() {
        return Err(KErr::of(
            "TypeError",
            "expected str, bytes or os.PathLike object, not NoneType",
        ));
    } else {
        got?
    };
    let crd = lk::loads(if text.is_empty() { "{}" } else { &text })?;
    let p = kd::kube_custom_page(&crd);
    CUSTOM.lock().unwrap().insert(ck, p.clone());
    Ok(p)
}

fn page_json(p: &Page, served: bool) -> Value {
    json!({"title": p.title, "resource": p.resource, "crd": p.crd, "namespaced": p.namespaced, "served": served,
        "optional": p.known, "source": p.source})
}

fn rows(page: &Page, items: &[Value], ctx: &Mctx, columns: &[Arc<kd::Column>]) -> Value {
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
        let containers: Vec<Value> = if page.resource == "pods" {
            kd::kube_containers(raw, ctx.now)
                .into_iter()
                .map(|(name, look, words, init)| json!({"name": name, "look": look, "words": words, "init": init}))
                .collect()
        } else {
            vec![]
        };
        let annotations = kd::get(meta, "annotations").filter(|a| py::truthy(a));
        out.push(json!({
            "cells": row.texts, "keys": row.keys, "tones": tones, "tips": tips,
            "name": row.name, "namespace": row.namespace, "uid": kd::kube_uid(raw).text(),
            "version": field(Some(meta), "resourceVersion"),
            "owner_kind": field(owner, "kind"), "owner_name": field(owner, "name"),
            "containers": containers,
            "default": field(annotations, "kubectl.kubernetes.io/default-container"),
        }));
    }
    Value::Array(out)
}

fn metrics(page: &Page, ctx: &Mctx) -> Value {
    if page.resource == "pods" {
        json!(ctx.metrics.is_some())
    } else if page.resource == "nodes" {
        json!(ctx.node_metrics.is_some())
    } else {
        Value::Null
    }
}

/// paths.tilde: a path as people say it.
fn tilde(path: &str) -> String {
    let home = crate::state::home()
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string();
    if !home.is_empty()
        && !path.is_empty()
        && (path == home || path.starts_with(&format!("{home}/")))
    {
        format!("~{}", &path[home.len()..])
    } else {
        path.to_string()
    }
}

fn contexts(contexts: Option<&[KubeContext]>) -> Map<String, Value> {
    let all;
    let cs = match contexts {
        Some(c) => c,
        None => {
            all = lk::kube_contexts();
            &all
        }
    };
    let listed: Vec<Value> = cs
        .iter()
        .filter(|c| !c.cluster_only)
        .map(|c| {
            json!({"name": c.name, "server": c.server.clone().unwrap_or_default(), "current": c.current,
                "local": lk::kube_local(c.server.as_deref())})
        })
        .collect();
    let paths: Vec<String> = lk::kubeconfig_paths().iter().map(|p| tilde(p)).collect();
    let mut out = Map::new();
    out.insert("contexts".into(), Value::Array(listed));
    out.insert(
        "where".into(),
        json!(if paths.is_empty() {
            say("kube.no_kubeconfig", &[])
        } else {
            paths.join(", ")
        }),
    );
    out
}

fn fault(said: &str, context: &str) -> Value {
    let signin = kd::kube_signin(context);
    let mut m = kd::kube_diagnose(said, Some(&signin)).json();
    m.insert("said".into(), json!(said));
    Value::Object(m)
}

/// A read that failed: the context gone from the kubeconfig (removed), or why the cluster can't be read (fault).
fn failed(e: &KErr, context: &str) -> Map<String, Value> {
    let mut m = Map::new();
    if e.removed {
        m.insert("removed".into(), json!(true));
    } else {
        m.insert("fault".into(), fault(&e.said, context));
    }
    m
}

fn connect(context: &str) -> Map<String, Value> {
    let resources = match kd::kube_api_resources(context) {
        Ok(r) => r,
        Err(e) if e.kind == "KubeError" => return failed(&e, context),
        Err(e) => return failed(&e, context),
    };
    let spaces: Vec<String> = (|| {
        let text = lk::kube_get(context, &["namespaces", "-o", "json"]).ok()?;
        let got = lk::loads(if text.is_empty() { "{}" } else { &text }).ok()?;
        let mut names: Vec<String> = kd::get(&got, "items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|n| kd::km(n).get("name").map(py::str_of).unwrap_or_default())
            .collect();
        names.sort();
        Some(names)
    })()
    .unwrap_or_default();
    let nodes =
        lk::kube_get(context, &["nodes", "-o", "name"]).map_or(0, |t| t.split_whitespace().count());
    let sections: Vec<Value> = kd::KUBE_SECTIONS
        .iter()
        .map(|(title, pages)| {
            let pages: Vec<Value> = pages
                .iter()
                .map(|p| {
                    let served = p.source == "summary"
                        || p.api.is_empty()
                        || resources.contains(&p.api)
                        || resources.contains(&p.resource);
                    page_json(p, served)
                })
                .collect();
            json!({"title": title, "icon": kd::section_icon(title), "pages": pages})
        })
        .collect();
    let mut m = Map::new();
    m.insert("sections".into(), Value::Array(sections));
    m.insert(
        "namespaces".into(),
        json!(
            spaces
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        ),
    );
    m.insert("nodes".into(), json!(nodes));
    m
}

fn list(msg: &Value, context: &str) -> Result<Map<String, Value>, KErr> {
    let page = page(msg)?;
    let items = match kd::kube_list(context, &page, text(msg, "selector")) {
        Ok(items) => items,
        Err(e) if e.caught() => return Ok(failed(&e, context)),
        Err(e) => return Err(e),
    };
    let columns = kd::kube_page_columns(context, &page, &items);
    let ctx = kd::kube_metrics_ctx(context, &page);
    let mut m = Map::new();
    m.insert(
        "columns".into(),
        Value::Array(
            columns
                .iter()
                .map(|c| json!({"title": c.title, "kind": c.kind}))
                .collect(),
        ),
    );
    m.insert("rows".into(), rows(&page, &items, &ctx, &columns));
    m.insert("metrics".into(), metrics(&page, &ctx));
    if truthy_str(msg, "crd").is_some() && text(msg, "page").and_then(kd::page_of).is_none() {
        m.insert("page".into(), page_json(&page, true));
    }
    Ok(m)
}

// ---------------------------------------------------------------- Home's history
type Entry5 = [Option<String>; 5];
type Kept = Vec<(String, [Value; 4])>;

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
                            .map(|(ns, t)| {
                                (ns, [t[0].clone(), t[1].clone(), t[3].clone(), t[4].clone()])
                            })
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

fn sample(when: f64, kept: &Kept, namespaces: Option<&[String]>) -> Value {
    let rows: Vec<&[Value; 4]> = match namespaces {
        None => kept.iter().map(|(_, r)| r).collect(),
        Some(nss) => nss
            .iter()
            .filter_map(|ns| kept.iter().find(|(k, _)| k == ns).map(|(_, r)| r))
            .collect(),
    };
    let add = |i: usize| {
        let vals: Vec<&Value> = rows
            .iter()
            .map(|r| &r[i])
            .filter(|v| !v.is_null())
            .collect();
        if vals.is_empty() {
            Value::Null
        } else {
            py::sum(vals)
        }
    };
    json!({"at": py::float(when), "cpu_requests": py::or0v(&add(0)), "cpu_used": add(1),
        "memory_requests": py::or0v(&add(2)), "memory_used": add(3)})
}

/// Home: the stack's CPU and memory in the namespaces asked for, and how they went.
fn summary(msg: &Value, context: &str) -> Map<String, Value> {
    let namespaces: Option<Vec<String>> = msg
        .get("namespaces")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(py::str_of).collect());
    let since = msg.get("since").filter(|v| v.is_number()).map(py::f);
    let fresh = msg.get("fresh") == Some(&json!(true));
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
    let history: Vec<Value> = samples
        .iter()
        .filter(|(when, _)| since.is_none_or(|s| *when > s))
        .map(|(when, kept)| sample(*when, kept, ns))
        .collect();
    let mut s = kd::kube_summary(&read, ns);
    s.insert("history".into(), Value::Array(history));
    s.insert("every".into(), json!(kd::KUBE_REFRESH_S));
    s.insert("minutes".into(), json!((HISTORY_S / 60.0) as i64));
    s.insert("began".into(), py::float(began));
    let mut m = Map::new();
    m.insert("summary".into(), Value::Object(s));
    m
}

// ---------------------------------------------------------------- an object's YAML, its owner; acting
fn yaml(msg: &Value, context: &str) -> Result<Map<String, Value>, KErr> {
    let page = page(msg)?;
    let namespace = truthy_str(msg, "namespace").unwrap_or("");
    let name = text(msg, "name");
    let mut m = Map::new();
    if page.source == "secrets" || page.source == "helm" {
        let items = kd::kube_list(context, &page, None)?;
        let pick = |o: &Value| {
            let meta = kd::km(o);
            let n = kd::get(meta, "name")
                .filter(|v| py::truthy(v))
                .or(kd::get(o, "name"));
            let ns = kd::get(meta, "namespace")
                .filter(|v| py::truthy(v))
                .or(kd::get(o, "namespace").filter(|v| py::truthy(v)))
                .cloned()
                .unwrap_or(json!(""));
            n.cloned().unwrap_or(Value::Null) == name.map_or(Value::Null, |n| json!(n))
                && ns == json!(namespace)
        };
        let item = items.iter().find(|o| pick(o)).cloned().unwrap_or(json!({}));
        if page.source == "secrets" {
            let keys: Vec<String> = kd::get(&item, "keys")
                .filter(|v| py::truthy(v))
                .and_then(Value::as_array)
                .map(|a| a.iter().map(py::str_of).collect())
                .unwrap_or_default();
            let kind = item
                .as_object()
                .and_then(|o| o.get("type"))
                .map_or(String::new(), py::str_of);
            m.insert(
                "text".into(),
                json!(kd::kube_secret_yaml(
                    namespace,
                    name.unwrap_or("None"),
                    &kind,
                    &keys
                )),
            );
            m.insert("file".into(), json!("secret.yaml"));
        } else {
            m.insert("text".into(), json!(py::dumps(&item, Some(2), false)));
            m.insert("file".into(), json!("release.json"));
        }
        m.insert("refs".into(), json!([]));
        return Ok(m);
    }
    let mut args = vec![Some(page.resource.as_str()), name, Some("-o"), Some("yaml")];
    if !namespace.is_empty() {
        args.extend([Some("-n"), Some(namespace)]);
    }
    match lk::kube_get_opt(context, &args, 30.0) {
        Ok(text) => {
            let refs: Vec<Value> = kd::kube_yaml_refs(&text, Some(namespace).filter(|n| !n.is_empty()))
                .into_iter()
                .map(|(line, col, n, (k, nm, ns))| {
                    json!({"line": line, "column": col, "length": n, "kind": k, "name": nm, "namespace": ns.unwrap_or_default()})
                })
                .collect();
            m.insert("text".into(), json!(text));
            m.insert("file".into(), json!("object.yaml"));
            m.insert("refs".into(), Value::Array(refs));
        }
        Err(e) if e.kind == "KubeError" => {
            if e.removed {
                m.insert("removed".into(), json!(true));
                return Ok(m);
            }
            let d = kd::kube_diagnose(&e.said, None);
            m.insert("text".into(), json!(format!("# {}: {}\n", d.title, d.why)));
            m.insert("file".into(), json!("object.yaml"));
            m.insert("refs".into(), json!([]));
        }
        Err(e) => return Err(e),
    }
    Ok(m)
}

fn owner(msg: &Value, context: &str) -> Result<Map<String, Value>, KErr> {
    let mut kind = msg.get("kind").cloned().unwrap_or(Value::Null);
    let mut name = msg.get("name").cloned().unwrap_or(Value::Null);
    let namespace = text(msg, "namespace");
    for _ in 0..3 {
        let Some(resource) = kind.as_str().and_then(kd::kube_climb) else {
            break;
        };
        let got = lk::kube_get_opt(
            context,
            &[
                Some(resource),
                name.as_str(),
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
        if !k.is_some_and(py::truthy) || !n.is_some_and(py::truthy) {
            break;
        }
        (kind, name) = (k.unwrap().clone(), n.unwrap().clone());
    }
    let resource = match kind.as_str() {
        Some(k) => kd::kube_climb(k).map_or_else(|| kd::kube_resource(k), str::to_owned),
        None => {
            return Err(KErr::of(
                "AttributeError",
                format!("'{}' object has no attribute 'lower'", py_type(&kind)),
            ));
        }
    };
    let mut m = Map::new();
    m.insert("kind".into(), kind);
    m.insert("name".into(), name);
    m.insert("resource".into(), json!(resource));
    Ok(m)
}

fn py_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int",
        Value::Number(_) => "float",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// The context a request is for: its name, with the server the head knows it by when it says one.
fn key_of(msg: &Value) -> (Option<&str>, Option<&str>) {
    (text(msg, "context"), text(msg, "server"))
}

fn server_of(msg: &Value) -> Option<&str> {
    text(msg, "server")
}

fn applied(msg: &Value, context: &str) -> Result<Map<String, Value>, KErr> {
    let manifest = text(msg, "manifest").filter(|m| !py::strip(m).is_empty());
    let Some(manifest) = manifest else {
        return Err(KErr::of("ValueError", "kube's apply needs a manifest"));
    };
    let mut args = lk::kube_target(context, server_of(msg));
    args.extend(["apply", "-f", "-"].map(String::from));
    if let Some(ns) = truthy_str(msg, "namespace") {
        args.extend(["-n".to_string(), ns.to_string()]);
    }
    let said = lk::kube_run("kubectl", &args, 120.0, Some(manifest))?;
    let mut m = Map::new();
    m.insert("said".into(), json!(py::strip(&said)));
    Ok(m)
}

fn log(msg: &Value, context: &str) -> Result<Map<String, Value>, KErr> {
    let namespace = truthy_str(msg, "namespace").unwrap_or("");
    let name = truthy_str(msg, "name");
    let (Some(name), false) = (name, namespace.is_empty()) else {
        return Err(KErr::of(
            "ValueError",
            "kube's logs needs a pod's namespace and name",
        ));
    };
    let tail = msg
        .get("tail")
        .and_then(Value::as_i64)
        .filter(|t| *t > 0)
        .unwrap_or(kd::KUBE_LOG_TAIL);
    let mut args = lk::kube_target(context, server_of(msg));
    args.extend([
        "logs".into(),
        format!("--tail={tail}"),
        "-n".into(),
        namespace.into(),
        name.into(),
    ]);
    if let Some(c) = truthy_str(msg, "container") {
        args.extend(["-c".into(), c.into()]);
    }
    if msg.get("previous").is_some_and(py::truthy) {
        args.push("--previous".into());
    }
    let text = lk::kube_run("kubectl", &args, 60.0, None)?;
    let mut m = Map::new();
    m.insert("text".into(), json!(text));
    Ok(m)
}

/// hostdocker.run_command: {text, status} for argv run with nothing on its stdin, its stdout and stderr together,
/// stopped after timeout seconds (EXEC_S; EXEC_MOST_S at most).
fn run_command(argv: &[String], timeout: Option<&Value>) -> Map<String, Value> {
    let timeout = match timeout {
        Some(t) if t.is_number() && py::f(t) > 0.0 => py::f(t).min(EXEC_MOST_S),
        _ => EXEC_S,
    };
    let reply = |text: String, status: i64| {
        let mut m = Map::new();
        m.insert("text".into(), json!(text));
        m.insert("status".into(), json!(status));
        m
    };
    let tail =
        |b: &[u8]| String::from_utf8_lossy(&b[b.len().saturating_sub(EXEC_BYTES)..]).into_owned();
    let spawned = (|| {
        let (reader, writer) = std::io::pipe()?;
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(writer.try_clone()?)
            .stderr(writer);
        let child = cmd.spawn();
        drop(cmd);
        Ok::<_, std::io::Error>((child?, reader))
    })();
    let (mut child, mut reader) = match spawned {
        Ok(got) => got,
        Err(e) => return reply(os_text(&e, Some(&PathBuf::from(&argv[0]))), 127),
    };
    let out = Arc::new(Mutex::new(Vec::new()));
    let (done_tx, done_rx) = mpsc::channel();
    {
        let out = out.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 65536];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                out.lock().unwrap().extend_from_slice(&buf[..n]);
            }
            let _ = done_tx.send(());
        });
    }
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    let status = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break Some(status);
        }
        if Instant::now() >= deadline {
            break None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    match status {
        Some(status) => {
            let _ = done_rx.recv_timeout(Duration::from_secs(1));
            use std::os::unix::process::ExitStatusExt;
            let code = status
                .code()
                .map_or_else(|| -(status.signal().unwrap_or(0) as i64), i64::from);
            let got = out.lock().unwrap().clone();
            reply(tail(&got), code)
        }
        None => {
            let _ = child.kill();
            let _ = child.wait();
            let got = out.lock().unwrap().clone();
            reply(
                tail(&got)
                    + &say(
                        "docker.exec_timed_out",
                        &[("seconds", json!(py::round(timeout)))],
                    ),
                -9,
            )
        }
    }
}

fn exec(msg: &Value, context: &str) -> Result<Map<String, Value>, KErr> {
    let namespace = truthy_str(msg, "namespace").unwrap_or("");
    let (Some(name), false) = (truthy_str(msg, "name"), namespace.is_empty()) else {
        return Err(KErr::of(
            "ValueError",
            "kube's exec needs a pod's namespace and name",
        ));
    };
    let command: Option<Vec<String>> = msg
        .get("command")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .and_then(|a| a.iter().map(|c| c.as_str().map(str::to_owned)).collect());
    let Some(command) = command else {
        return Err(KErr::of(
            "ValueError",
            "kube's exec needs a command: its argv",
        ));
    };
    let mut argv = vec![lk::kube_tool("kubectl")];
    argv.extend(lk::kube_target(context, server_of(msg)));
    argv.extend(["exec".into(), "-n".into(), namespace.into(), name.into()]);
    if let Some(c) = truthy_str(msg, "container") {
        argv.extend(["-c".into(), c.into()]);
    }
    argv.push("--".into());
    argv.extend(command);
    Ok(run_command(&argv, msg.get("timeout")))
}

const ARGS: [&str; 9] = [
    "context",
    "namespace",
    "name",
    "pod",
    "container",
    "kind",
    "page",
    "crd",
    "selector",
];

/// The first name in a request that kubectl would take for an option (one that starts with -), or None.
fn unsafe_arg(msg: &Value) -> Option<&'static str> {
    if let Some(k) = ARGS
        .iter()
        .find(|k| text(msg, k).is_some_and(|v| v.starts_with('-')))
    {
        return Some(k);
    }
    match msg.get("namespaces") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => None,
        _ => Some("namespaces"),
    }
}

/// The reply's fields for a kube request.
pub(crate) fn answer(_host: &Host, msg: &Value) -> Answer {
    let what = msg.get("what").cloned().unwrap_or(Value::Null);
    let mut out = Map::new();
    out.insert("what".into(), what.clone());
    if let Some(bad) = unsafe_arg(msg) {
        out.insert("error".into(), json!(format!("{bad} can't start with -")));
        return Ok(Value::Object(out));
    }
    if let Some(missing) = deps::missing("kubectl") {
        out.insert("missing".into(), missing);
        return Ok(Value::Object(out));
    }
    let what = what.as_str().unwrap_or_default();
    let got: Result<Option<Map<String, Value>>, KErr> = (|| {
        if what == "contexts" {
            return Ok(Some(contexts(None)));
        }
        let Some(context) = truthy_str(msg, "context") else {
            let mut m = Map::new();
            m.insert("error".into(), json!("kube needs a context"));
            return Ok(Some(m));
        };
        let (name, server) = key_of(msg);
        if lk::kube_removed(name, server, None) {
            let mut m = Map::new();
            m.insert("removed".into(), json!(true));
            return Ok(Some(m));
        }
        Ok(Some(match what {
            "check" => Map::new(),
            "connect" => connect(context),
            "list" => list(msg, context)?,
            "yaml" => yaml(msg, context)?,
            "owner" => owner(msg, context)?,
            "summary" => summary(msg, context),
            "delete" => {
                let said = kd::kube_delete(
                    context,
                    text(msg, "namespace"),
                    text(msg, "name"),
                    msg.get("force").is_some_and(py::truthy),
                    server_of(msg),
                )?;
                let mut m = Map::new();
                m.insert("said".into(), json!(said));
                m
            }
            "apply" => applied(msg, context)?,
            "logs" => log(msg, context)?,
            "exec" => exec(msg, context)?,
            _ => return Ok(None),
        }))
    })();
    match got {
        Ok(Some(fields)) => out.extend(fields),
        Ok(None) => {
            out.insert(
                "error".into(),
                json!("kube takes contexts, check, connect, list, yaml, owner, summary, delete, apply, logs or exec"),
            );
        }
        Err(e) if e.caught() => {
            if e.removed {
                out.insert("removed".into(), json!(true));
            } else {
                out.insert("error".into(), json!(e.last));
            }
        }
        Err(e) => return Err(kube_failure(e)),
    }
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------- following
/// A kubectl a follow runs: its pid while it runs (None once it's been waited for), to stop it from elsewhere.
#[derive(Clone, Default)]
struct Proc(Arc<Mutex<Option<u32>>>);

impl Proc {
    fn terminate(&self) {
        if let Some(pid) = *self.0.lock().unwrap() {
            // SAFETY: kill(2) on a child of ours not yet waited for (the pid is cleared before it's reaped).
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
    }
    /// Stopped as Python's stop(conn) does: terminated, killed if it lingers 3 s.
    fn stop(&self) {
        self.terminate();
        let me = self.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(3));
            if let Some(pid) = *me.0.lock().unwrap() {
                // SAFETY: as in terminate.
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
        });
    }
    fn wait(&self, child: &mut Child) -> i64 {
        use std::os::unix::process::ExitStatusExt;
        let status = loop {
            if let Ok(Some(s)) = child.try_wait() {
                break s;
            }
            thread::sleep(Duration::from_millis(10));
        };
        // (try_wait reaped it: the pid cleared at once after)
        *self.0.lock().unwrap() = None;
        status
            .code()
            .map_or_else(|| -(status.signal().unwrap_or(0) as i64), i64::from)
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

fn end(req: &Value, code: i64, extra: Option<(&str, Value)>) -> Value {
    let mut m = json!({"op": "kube_end", "req": req, "code": code});
    if let Some((k, v)) = extra {
        m[k] = v;
    }
    m
}

fn key_error(k: &str) -> KErr {
    KErr::of("KeyError", format!("'{k}'"))
}

fn need<'a>(msg: &'a Value, k: &str) -> Result<&'a str, KErr> {
    msg.get(k)
        .ok_or_else(|| key_error(k))
        .map(|v| v.as_str().unwrap_or_default())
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

fn logs(tx: &Sender, req: &Value, msg: &Value) -> Result<(), KErr> {
    let previous = msg.get("previous").is_some_and(py::truthy);
    let context = need(msg, "context")?;
    let mut args = lk::kube_target(context, server_of(msg));
    args.extend([
        "logs".to_string(),
        if previous { "--previous" } else { "-f" }.to_string(),
        format!("--tail={}", kd::KUBE_LOG_TAIL),
        "-n".into(),
        need(msg, "namespace")?.into(),
        need(msg, "pod")?.into(),
        "-c".into(),
        need(msg, "container")?.into(),
    ]);
    let proc = Proc::default();
    let (name, server) = key_of(msg);
    let gone = Gone::new(name, server, proc.clone());
    let mut code = 0;
    for again in [true, false] {
        let (mut child, out) = match start(&args, true, &proc, tx) {
            Ok(got) => got,
            Err(e) => {
                let _ = tx.send(end(req, 1, Some(("said", json!(e.to_string())))));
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
            let _ = tx.send(json!({"op": "kube_text", "req": req, "text": held}));
        }
        break;
    }
    if gone.is() || code != 0 && lk::kube_removed(name, server, None) {
        let _ = tx.send(end(
            req,
            if code != 0 { code } else { 1 },
            Some(("removed", json!(true))),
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
    req: &Value,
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
            let _ = tx.send(json!({"op": "kube_text", "req": req, "text": text}));
        }
        if finished {
            break;
        }
    }
    (proc.wait(child), held)
}

/// A watch's events put in objects, by uid (one the same version is no change): whether any was.
fn apply_events(objects: &mut Map<String, Value>, events: &[Value]) -> bool {
    let mut changed = false;
    for event in events {
        let o = event
            .get("object")
            .filter(|o| py::truthy(o))
            .cloned()
            .unwrap_or(json!({}));
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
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

fn watch(tx: &Sender, req: &Value, msg: &Value) -> Result<(), KErr> {
    let proc = Proc::default();
    let (name, server) = key_of(msg);
    let gone = Gone::new(name, server, proc.clone());
    watching(tx, req, msg, &gone, &proc)
}

/// A kind's list watched (kubectl get --watch), its rows sent as they change; till the connection goes, or the
/// context goes from the kubeconfig (kube_end, removed).
fn watching(tx: &Sender, req: &Value, msg: &Value, gone: &Gone, proc: &Proc) -> Result<(), KErr> {
    let context = need(msg, "context")?.to_string();
    let page = page(msg)?;
    if page.source != "kubectl" {
        let _ = tx.send(end(
            req,
            1,
            Some(("said", json!("that kind isn't watched"))),
        ));
        return Ok(());
    }
    let (name, server) = key_of(msg);
    let removed = |code: i64| {
        if gone.is() || code != 0 && lk::kube_removed(name, server, None) {
            let _ = tx.send(end(
                req,
                if code != 0 { code } else { 1 },
                Some(("removed", json!(true))),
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
        let _ = tx.send(
            json!({"op": "kube_rows", "req": req, "rows": rows(&page, &items, &ctx, &columns),
            "metrics": metrics(&page, &ctx), "note": note}),
        );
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
fn follow_contexts(tx: &Sender, req: &Value) {
    let changed = Arc::new((Mutex::new(false), Condvar::new()));
    let c = changed.clone();
    let unwatch = lk::kube_contexts_watch(move |_| {
        *c.0.lock().unwrap() = true;
        c.1.notify_all();
    });
    let reply = |fields: Map<String, Value>| {
        let mut m = json!({"op": "kube_contexts", "req": req});
        m.as_object_mut().unwrap().extend(fields);
        let _ = tx.send(m);
    };
    reply(contexts(None));
    while !tx.is_closed() {
        let flag = changed.0.lock().unwrap();
        let (mut flag, _) = changed
            .1
            .wait_timeout_while(flag, Duration::from_secs(1), |f| !*f)
            .unwrap();
        if std::mem::take(&mut *flag) {
            drop(flag);
            reply(contexts(None));
        }
    }
    unwatch();
}

/// kube_follow: a pod's log followed, or a kind's list watched, on this connection till it closes. Blocking.
pub(crate) fn follow(_host: &Host, msg: &Value, tx: &Sender) {
    let req = msg.get("req").cloned().unwrap_or(Value::Null);
    if let Some(bad) = unsafe_arg(msg) {
        let _ = tx.send(end(
            &req,
            1,
            Some(("said", json!(format!("{bad} can't start with -")))),
        ));
        return;
    }
    let what = msg.get("what").and_then(Value::as_str).unwrap_or_default();
    let (name, server) = key_of(msg);
    let got = match what {
        "contexts" => {
            follow_contexts(tx, &req);
            Ok(())
        }
        "logs" | "watch" if lk::kube_removed(name, server, None) => {
            let _ = tx.send(end(&req, 1, Some(("removed", json!(true)))));
            Ok(())
        }
        "logs" => logs(tx, &req, msg),
        "watch" => watch(tx, &req, msg),
        _ => {
            let _ = tx.send(json!({"op": "error", "req": req, "error": "kube_follow takes contexts, logs or watch"}));
            Ok(())
        }
    };
    if let Err(e) = got {
        if matches!(e.kind, "TypeError" | "AttributeError") {
            // (not one Python's follow catches: the thread dies with it, nothing more sent)
            eprintln!("kube-follow: {}: {}", e.kind, e.last);
            return;
        }
        let _ = tx.send(end(&req, 1, Some(("said", json!(e.last)))));
    }
}
