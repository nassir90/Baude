//! Deciders (Python's baudelib/deciders.py, with ServerRunning's deciders_op and decide): the decision models a host
//! knows, servers that answer Strands Decider's System One API. Kept in deciders.json in the host's state folder,
//! [{id, name, url}]; whether each answers is looked at again every MAX_AGE seconds as it's asked for, and said with
//! it, to heads (deciders) and to the mesh in this host's record (no URL). decide asks one of this host's here, or
//! carries the question to the member that has it. Every look and question runs off the host's lock.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

use crate::{
    server::{Host, Server, error, reply},
    state::{read_json, truthy},
    wording::say,
};

const FILE: &str = "deciders.json";
const MAX: usize = 32;
const MAX_AGE: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(2);
const DECIDE: Duration = Duration::from_secs(baude_wire::constants::INFER_S as u64);
const ANSWER_KEYS: &[&str] = &[
    "type",
    "choice",
    "noul",
    "score",
    "probabilities",
    "legend",
    "confidence",
];

#[derive(Clone, PartialEq)]
struct Entry {
    id: String,
    name: String,
    url: String,
}

/// Why one couldn't be asked: Unavailable (can't be asked now), Blind (pictures its model can't see), Refused (a
/// question it won't take: a 4xx).
enum Failed {
    Unavailable(String),
    Blind,
    Refused(String),
}

#[derive(Default)]
struct Inner {
    kept: Vec<Entry>,
    status: HashMap<String, (Value, Instant)>,
}

/// A host's deciders and whether each answers, as last looked at; and what the mesh was last told of them.
pub(crate) struct Deciders {
    path: PathBuf,
    inner: Mutex<Inner>,
    pub published: Mutex<Value>,
}

fn id_ok(id: &str) -> bool {
    let mut chars = id.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.len() <= 31
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// An id for a decider named name: its words in lower case, joined by -.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = cut(out.trim_matches('-'), 31);
    if out.is_empty() {
        "decider".into()
    } else {
        out
    }
}

/// A decider's base URL as given, its /v1/systemone or a trailing / taken off; None if it isn't one.
fn clean_url(url: &Value) -> Option<String> {
    let url = baude_wire::py::strip(url.as_str()?).trim_end_matches('/');
    let url = url
        .strip_suffix("/v1/systemone")
        .or_else(|| url.strip_suffix("/v1"))
        .unwrap_or(url);
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = if host.starts_with('[') {
        host.split(']')
            .next()
            .unwrap_or_default()
            .trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or_default()
    };
    (!host.is_empty()).then(|| url.to_owned())
}

fn local(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or_default();
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    let host = if host.starts_with('[') {
        host.trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default()
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1") || host.ends_with(".localhost")
}

/// Why a server didn't answer, said after its name (providers.unreachable).
fn unreachable(url: &str, why: &str) -> String {
    let low = why.to_lowercase();
    if low.contains("refused") {
        say("model_providers.not_running", &[("url", json!(url))])
    } else if low.contains("timed out") {
        say("model_providers.not_answering", &[("url", json!(url))])
    } else {
        say(
            "model_providers.said",
            &[("url", json!(url)), ("why", json!(why))],
        )
    }
}

/// The server's JSON answer (body: POSTed as JSON). Err(Unavailable) if it doesn't answer; Err(Refused) for a 4xx.
fn fetch(url: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, Failed> {
    let base = url
        .strip_suffix("/health")
        .or_else(|| url.strip_suffix("/v1/systemone"))
        .unwrap_or(url);
    let mut config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false);
    if local(url) {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config.build().into();
    let answer = match body {
        None => agent
            .get(url)
            .header("Content-Type", "application/json")
            .call(),
        Some(body) => agent
            .post(url)
            .header("Content-Type", "application/json")
            .send(baude_wire::py::dumps(body).as_bytes()),
    };
    let mut answer = match answer {
        Ok(answer) => answer,
        Err(ureq::Error::Timeout(_)) => {
            return Err(Failed::Unavailable(unreachable(base, "timed out")));
        }
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            return Err(Failed::Unavailable(unreachable(base, "Connection refused")));
        }
        Err(e) => return Err(Failed::Unavailable(unreachable(base, &e.to_string()))),
    };
    let status = answer.status();
    let data = answer.body_mut().read_to_vec().unwrap_or_default();
    if status.as_u16() >= 400 {
        let said = serde_json::from_slice::<Value>(if data.is_empty() { b"{}" } else { &data })
            .ok()
            .map(|v| v["detail"].clone())
            .unwrap_or(Value::Null);
        let reason = status.canonical_reason().unwrap_or_default();
        let text = match &said {
            Value::String(s) => s.clone(),
            v if truthy(v) => baude_wire::py::dumps(v),
            _ => reason.to_owned(),
        };
        let code = status.as_u16();
        if (400..500).contains(&code) && ![404, 408, 429].contains(&code) {
            return Err(Failed::Refused(format!("{code}: {text}")));
        }
        return Err(Failed::Unavailable(unreachable(
            base,
            &format!("{code}: {text}"),
        )));
    }
    serde_json::from_slice(&data)
        .map_err(|_| Failed::Unavailable(say("deciders.not_decider", &[("url", json!(base))])))
}

/// Whether entry's server answers as a decider now: {reachable, model, error, vision}.
fn look(entry: &Entry, timeout: Duration) -> Value {
    let health = match fetch(&format!("{}/health", entry.url), None, timeout) {
        Ok(health) => health,
        Err(Failed::Unavailable(e) | Failed::Refused(e)) => {
            return json!({"reachable": false, "model": null, "error": e, "vision": null});
        }
        Err(Failed::Blind) => unreachable!(),
    };
    if !health.is_object() || !matches!(&health["status"], Value::Null) && health["status"] != "ok"
    {
        return json!({"reachable": false, "model": null, "error": say("deciders.not_decider", &[("url", json!(entry.url))]),
                      "vision": null});
    }
    let model = if truthy(&health["model"]) {
        &health["model"]
    } else {
        &health["checkpoint"]
    };
    let model = truthy(model).then(|| cut(&baude_wire::py::py_str(model), 200));
    let vision = if health["vision"].is_boolean() {
        health["vision"].clone()
    } else {
        Value::Null
    };
    json!({"reachable": true, "model": model, "error": null, "vision": vision})
}

/// A server's answers, by question, with what the wire has of each.
fn clean_answers(answers: &Value) -> Value {
    let mut out = Map::new();
    for (name, a) in answers.as_object().into_iter().flatten() {
        if let Some(a) = a.as_object() {
            let mut one: Map<String, Value> = ANSWER_KEYS
                .iter()
                .filter_map(|k| a.get(*k).map(|v| ((*k).to_owned(), v.clone())))
                .collect();
            for k in ["probabilities", "legend"] {
                if one.get(k).is_some_and(|v| !v.is_object()) {
                    one.remove(k);
                }
            }
            out.insert(name.clone(), Value::Object(one));
        }
    }
    Value::Object(out)
}

impl Deciders {
    pub fn load(dir: &Path) -> Arc<Self> {
        let path = dir.join(FILE);
        let kept = read_json(&path).unwrap_or(Value::Null);
        let mut entries = Vec::new();
        for e in kept.as_array().into_iter().flatten() {
            let url = if e.is_object() {
                clean_url(&e["url"])
            } else {
                None
            };
            if let (Some(url), Some(id)) = (url, e["id"].as_str().filter(|id| id_ok(id))) {
                let name = if truthy(&e["name"]) {
                    baude_wire::py::py_str(&e["name"])
                } else {
                    id.to_owned()
                };
                entries.push(Entry {
                    id: id.to_owned(),
                    name: cut(&name, 64),
                    url,
                });
            }
        }
        Arc::new(Self {
            path,
            inner: Mutex::new(Inner {
                kept: entries,
                status: HashMap::new(),
            }),
            published: Mutex::new(json!([])),
        })
    }

    fn save(&self, kept: &[Entry]) -> std::io::Result<()> {
        let all: Vec<Value> = kept
            .iter()
            .map(|e| json!({"id": e.id, "name": e.name, "url": e.url}))
            .collect();
        crate::atomic::write_json(
            &self.path,
            &json!(all),
            Some(1),
            crate::atomic::Options::default(),
        )
        .map(|_| ())
    }

    fn entries(&self) -> Vec<Entry> {
        self.inner.lock().unwrap().kept.clone()
    }

    /// One of this host's, by its id or its name (any case).
    fn find(&self, name: &str) -> Option<Entry> {
        let low = baude_wire::py::strip(name).to_lowercase();
        self.entries()
            .into_iter()
            .find(|e| e.id == low || e.name.to_lowercase() == low)
    }

    fn add(&self, name: &Value, url: &Value) -> Result<Value, String> {
        let name = cut(baude_wire::py::strip(name.as_str().unwrap_or_default()), 64);
        let base = clean_url(url);
        if name.is_empty() {
            return Err(say("deciders.named", &[]));
        }
        let Some(base) = base else {
            return Err(say("deciders.bad_url", &[]));
        };
        let id = {
            let mut inner = self.inner.lock().unwrap();
            if inner
                .kept
                .iter()
                .any(|e| e.name.to_lowercase() == name.to_lowercase())
            {
                return Err(say("deciders.taken", &[("name", json!(name))]));
            }
            let sid = slug(&name);
            let (mut id, mut n) = (sid.clone(), 2);
            while inner.kept.iter().any(|e| e.id == id) {
                id = format!("{}-{n}", cut(&sid, 28));
                n += 1;
            }
            inner.kept.push(Entry {
                id: id.clone(),
                name,
                url: base,
            });
            self.save(&inner.kept)
                .map_err(|e| crate::state::os_text(&e, Some(&self.path)))?;
            id
        };
        Ok(self.test(&id))
    }

    fn remove(&self, id: &Value) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let was = inner.kept.len();
        inner.kept.retain(|e| Some(e.id.as_str()) != id.as_str());
        if let Some(id) = id.as_str() {
            inner.status.remove(id);
        }
        if inner.kept.len() != was {
            self.save(&inner.kept)
                .map_err(|e| crate::state::os_text(&e, Some(&self.path)))?;
        }
        Ok(())
    }

    /// One of this host's looked at now: shown's, or null.
    fn test(&self, id: &str) -> Value {
        let Some(e) = self.entries().into_iter().find(|e| e.id == id) else {
            return Value::Null;
        };
        self.took(&e.id, look(&e, TIMEOUT));
        self.shown(&e)
    }

    fn took(&self, id: &str, found: Value) {
        self.inner
            .lock()
            .unwrap()
            .status
            .insert(id.to_owned(), (found, Instant::now()));
    }

    fn shown(&self, e: &Entry) -> Value {
        let inner = self.inner.lock().unwrap();
        let st = inner
            .status
            .get(&e.id)
            .map(|s| s.0.clone())
            .unwrap_or_else(|| json!({}));
        json!({"value": e.id, "id": e.id, "name": e.name, "url": e.url, "reachable": truthy(&st["reachable"]),
               "model": st["model"], "error": st["error"]})
    }

    /// Every one of this host's, looked at again if it's MAX_AGE old (fresh: now), each at once on a thread of its own.
    pub fn listing(self: &Arc<Self>, fresh: bool) -> Vec<Value> {
        let entries = self.entries();
        let stale: Vec<Entry> = {
            let inner = self.inner.lock().unwrap();
            entries
                .iter()
                .filter(|e| {
                    fresh
                        || inner
                            .status
                            .get(&e.id)
                            .is_none_or(|s| s.1.elapsed() >= MAX_AGE)
                })
                .cloned()
                .collect()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        for e in &stale {
            let (me, e, tx) = (self.clone(), e.clone(), tx.clone());
            std::thread::spawn(move || {
                me.took(&e.id, look(&e, TIMEOUT));
                let _ = tx.send(());
            });
        }
        let deadline = Instant::now() + TIMEOUT * 2 + Duration::from_secs(1);
        for _ in &stale {
            if rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .is_err()
            {
                break;
            }
        }
        entries.iter().map(|e| self.shown(e)).collect()
    }

    /// This host's, as the mesh is told of them: no URL.
    fn published_of(listed: &[Value]) -> Value {
        json!(
            listed
                .iter()
                .map(|d| {
                    let mut one =
                        json!({"id": d["id"], "name": d["name"], "reachable": d["reachable"]});
                    for k in ["model", "error"] {
                        if truthy(&d[k]) {
                            one[k] = d[k].clone();
                        }
                    }
                    one
                })
                .collect::<Vec<_>>()
        )
    }

    fn decide(&self, entry: &Entry, ask: &Value) -> Result<Value, Failed> {
        let questions = if truthy(&ask["questions"]) {
            ask["questions"].clone()
        } else {
            json!({})
        };
        let mut body = json!({"state": ask.get("state").cloned().unwrap_or(json!("")), "questions": questions});
        if truthy(&ask["images"]) {
            let looked = self
                .inner
                .lock()
                .unwrap()
                .status
                .get(&entry.id)
                .is_some_and(|s| s.0.get("vision").is_some());
            if !looked {
                self.took(&entry.id, look(entry, TIMEOUT));
            }
            if self
                .inner
                .lock()
                .unwrap()
                .status
                .get(&entry.id)
                .is_some_and(|s| s.0["vision"] == json!(false))
            {
                return Err(Failed::Blind);
            }
            body["images"] = ask["images"].clone();
        }
        let started = Instant::now();
        let got = match fetch(&format!("{}/v1/systemone", entry.url), Some(&body), DECIDE) {
            Ok(got) => got,
            Err(Failed::Unavailable(e)) => {
                self.took(
                    &entry.id,
                    json!({"reachable": false, "model": null, "error": e}),
                );
                return Err(Failed::Unavailable(e));
            }
            Err(other) => return Err(other),
        };
        if !got.is_object() || !got["answers"].is_object() {
            return Err(Failed::Unavailable(say(
                "deciders.not_decider",
                &[("url", json!(entry.url))],
            )));
        }
        {
            let mut inner = self.inner.lock().unwrap();
            let was = inner
                .status
                .get(&entry.id)
                .map(|s| s.0.clone())
                .unwrap_or_else(|| json!({}));
            let mut now = was.clone();
            now["reachable"] = json!(true);
            now["model"] = if truthy(&got["model"]) {
                got["model"].clone()
            } else {
                was["model"].clone()
            };
            now["error"] = Value::Null;
            inner.status.insert(entry.id.clone(), (now, Instant::now()));
        }
        let latency = match &got["latency_ms"] {
            Value::Number(n) => baude_wire::py::float(n.as_f64().unwrap_or(0.0)),
            _ => baude_wire::py::float(
                (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            ),
        };
        let model = if truthy(&got["model"]) {
            baude_wire::py::py_str(&got["model"])
        } else {
            String::new()
        };
        Ok(
            json!({"model": model, "answers": clean_answers(&got["answers"]), "latency_ms": latency}),
        )
    }
}

/// A member's deciders as its record said them, cut to size.
pub(crate) fn from_record(raw: &Value) -> Vec<Value> {
    raw.as_array()
        .into_iter()
        .flatten()
        .take(MAX)
        .filter_map(|d| {
            let id = d["id"].as_str().filter(|id| id_ok(id))?;
            let name = if truthy(&d["name"]) { baude_wire::py::py_str(&d["name"]) } else { id.to_owned() };
            let mut one = json!({"id": id, "name": cut(&name, 64), "reachable": d["reachable"] == json!(true)});
            if let Some(model) = d["model"].as_str() {
                one["model"] = json!(cut(model, 200));
            }
            if let Some(e) = d["error"].as_str() {
                one["error"] = json!(cut(e, 300));
            }
            Some(one)
        })
        .collect()
}

/// This host's deciders as they are now: the mesh told if that's news (mesh.deciders_changed).
fn changed(host: &Host, listed: &[Value]) {
    let decs = Deciders::published_of(listed);
    let mut server = host.lock().unwrap();
    let news = {
        let mut published = server.deciders.published.lock().unwrap();
        let news = *published != decs;
        if news {
            *published = decs;
        }
        news
    };
    if news {
        crate::mesh::Mesh::publish(&mut server);
    }
}

/// The deciders this host's record says it has, for the mesh.
pub(crate) fn published(server: &Server) -> Value {
    server.deciders.published.lock().unwrap().clone()
}

fn deciders_run(host: &Host, deciders: &Arc<Deciders>, msg: &Value) -> Value {
    let what = if truthy(&msg["what"]) {
        baude_wire::py::py_str(&msg["what"])
    } else {
        "list".to_owned()
    };
    let (mut tested, mut failed) = (Value::Null, None);
    let done = match what.as_str() {
        "add" => deciders.add(&msg["name"], &msg["url"]).map(|t| tested = t),
        "remove" => deciders.remove(&msg["id"]),
        "test" => {
            tested = msg["id"]
                .as_str()
                .map_or(Value::Null, |id| deciders.test(id));
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(e) = done {
        failed = Some(e);
    }
    let own = deciders.listing(what == "list");
    if what != "list" || failed.is_none() {
        changed(host, &own);
    }
    let server = host.lock().unwrap();
    let here = server.name().to_owned();
    let mut listed: Vec<Value> = own
        .into_iter()
        .map(|mut d| {
            d["host"] = Value::Null;
            d["host_name"] = json!(here);
            d
        })
        .collect();
    for (member, name, decs) in server.mesh.member_deciders(server.id(), &here) {
        for mut d in decs {
            d["value"] = json!(format!("{name}/{}", baude_wire::py::py_str(&d["id"])));
            d["host"] = json!(member);
            d["host_name"] = json!(name);
            d["url"] = Value::Null;
            listed.push(d);
        }
    }
    let mut out = json!({"what": what, "deciders": listed});
    if !tested.is_null() {
        out["tested"] = tested;
    }
    if let Some(e) = failed {
        out["error"] = json!(e);
    }
    reply(msg, "deciders", out)
}

/// deciders: this host's (with their URLs), then the other members' as their records say; one added, removed or
/// tested first. On a thread of its own, as looks take a while.
pub(crate) fn op(host: &Host, server: &Server, conn: u64, msg: &Value) {
    let deciders = server.deciders.clone();
    let (host, msg) = (host.clone(), msg.clone());
    tokio::task::spawn_blocking(move || {
        let answer = deciders_run(&host, &deciders, &msg);
        host.lock().unwrap().send(conn, answer);
    });
}

/// wire.said: an error reply as a person reads it.
fn said(got: &Value) -> String {
    [&got["error"], &got["detail"]]
        .into_iter()
        .filter(|x| truthy(x))
        .map(baude_wire::py::py_str)
        .collect::<Vec<_>>()
        .join(": ")
}

/// decide: asked of one of this host's deciders, or carried to the member that has it; decided either way
/// (unavailable: why it couldn't be asked).
pub(crate) fn decide(host: &Host, conn: u64, msg: &Value) {
    let (host, msg) = (host.clone(), msg.clone());
    tokio::spawn(async move {
        let answer = decide_run(&host, &msg).await;
        host.lock().unwrap().send(conn, answer);
    });
}

async fn decide_run(host: &Host, msg: &Value) -> Value {
    let name = msg["decider"]
        .as_str()
        .filter(|n| !baude_wire::py::strip(n).is_empty())
        .unwrap_or_default()
        .to_owned();
    let (here, me, deciders) = {
        let server = host.lock().unwrap();
        (
            server.name().to_owned(),
            server.id().to_owned(),
            server.deciders.clone(),
        )
    };
    let (member_name, which) = name
        .rsplit_once('/')
        .map_or((String::new(), name.clone()), |(h, w)| {
            (h.to_owned(), w.to_owned())
        });
    let gone = |host_name: &str| say("deciders.host_gone", &[("host", json!(host_name))]);
    if !member_name.is_empty()
        && member_name.to_lowercase() != here.to_lowercase()
        && member_name != me
    {
        let member = {
            let server = host.lock().unwrap();
            server.mesh.member_named(server.id(), &here, &member_name)
        };
        let Some(member) = member else {
            return reply(
                msg,
                "decided",
                json!({"decider": which, "host": member_name, "unavailable": gone(&member_name)}),
            );
        };
        let mut ask = json!({"op": "decide", "decider": which, "state": msg.get("state").cloned().unwrap_or(json!("")),
                             "questions": msg["questions"]});
        if truthy(&msg["images"]) {
            ask["images"] = msg["images"].clone();
        }
        let wait = Duration::from_secs(baude_wire::constants::SILENT_S as u64);
        return match crate::mesh::Mesh::ask_all(host, &member, &[ask], wait).await {
            Err(e) => {
                let why = if e.is_empty() { gone(&member_name) } else { e };
                reply(
                    msg,
                    "decided",
                    json!({"decider": which, "host": member_name, "unavailable": why}),
                )
            }
            Ok(mut got) => match got.pop() {
                Some(Ok(got)) if got["op"] == "decided" => {
                    let fields: Map<String, Value> = got
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(k, _)| *k != "op" && *k != "req")
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    reply(msg, "decided", Value::Object(fields))
                }
                Some(Ok(got)) => error(msg, &said(&got)),
                Some(Err(e)) => reply(
                    msg,
                    "decided",
                    json!({"decider": which, "host": member_name, "unavailable": e}),
                ),
                None => reply(
                    msg,
                    "decided",
                    json!({"decider": which, "host": member_name, "unavailable": gone(&member_name)}),
                ),
            },
        };
    }
    let (host, asked) = (host.clone(), msg.clone());
    tokio::task::spawn_blocking(move || {
        let msg = &asked;
        let entry = if which.is_empty() { deciders.entries().into_iter().next() } else { deciders.find(&which) };
        let Some(entry) = entry else {
            let unavailable = if which.is_empty() {
                say("deciders.none_here", &[("host", json!(here))])
            } else {
                say("deciders.no_such", &[("host", json!(here)), ("name", json!(which))])
            };
            return reply(msg, "decided", json!({"decider": which, "host": here, "unavailable": unavailable}));
        };
        let at = |e: &str| [("name", json!(entry.name)), ("host", json!(here)), ("why", json!(e))];
        match deciders.decide(&entry, msg) {
            Ok(got) => {
                let mut out = json!({"decider": entry.name, "host": here});
                for (k, v) in got.as_object().into_iter().flatten() {
                    out[k] = v.clone();
                }
                reply(msg, "decided", out)
            }
            Err(Failed::Unavailable(e)) => {
                let listed = deciders.listing(false);
                changed(&host, &listed);
                reply(msg, "decided", json!({"decider": entry.name, "host": here, "unavailable": say("deciders.unavailable", &at(&e))}))
            }
            Err(Failed::Blind) => error(msg, &say("deciders.blind", &at(""))),
            Err(Failed::Refused(e)) => error(msg, &say("deciders.said", &at(&e))),
        }
    })
    .await
    .unwrap_or_else(|e| error(msg, &e.to_string()))
}
