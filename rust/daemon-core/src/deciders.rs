//! Deciders: the decision models a host
//! knows, servers that answer Strands Decider's System One API. Kept in deciders.json in the host's state folder,
//! [{id, name, url}]; whether each answers is looked at again every MAX_AGE seconds as it's asked for, and said with
//! it, to heads (deciders) and to the mesh in this host's record (no URL). decide asks one of this host's here, or
//! carries the question to the member that has it. Every look and question runs off the host's lock.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use serde::Deserialize;

use crate::{
    given,
    outbox::Answerer,
    server::{Host, Server},
    state::number,
    wording::{say, say_with},
};

const FILE: &str = "deciders.json";
const MAX: usize = 32;
const MAX_AGE: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(2);
const DECIDE: Duration = Duration::from_secs(baude_wire::constants::INFER_S as u64);

#[derive(Clone, PartialEq)]
#[derive(serde::Serialize)]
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

/// Whether a decider answers, as last looked at.
#[derive(Clone, Debug, Default, PartialEq)]
struct Status {
    reachable: bool,
    model: Option<String>,
    error: Option<String>,
    /// Whether its model sees pictures (None: not said, or not looked at).
    vision: Option<bool>,
    /// Looked at its health (vision's known), not only asked.
    looked: bool,
}

/// What a decider's /health says.
#[derive(Debug, Default, Deserialize)]
struct Health {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    checkpoint: Option<String>,
    #[serde(default)]
    vision: Option<bool>,
}

/// What a decider answers a question with (its System One reply).
#[derive(Debug, Deserialize)]
struct Answered {
    #[serde(default)]
    model: Option<String>,
    /// Each question's answer (read as the wire's Decision, those that aren't one left out).
    answers: BTreeMap<String, crate::given::Lenient<Option<wire::Decision>>>,
    #[serde(default)]
    latency_ms: Option<f64>,
}

#[derive(Default)]
struct Inner {
    kept: Vec<Entry>,
    status: HashMap<String, (Status, Instant)>,
}

/// A host's deciders and whether each answers, as last looked at; and what the mesh was last told of them.
pub(crate) struct Deciders {
    path: PathBuf,
    inner: Mutex<Inner>,
    pub published: Mutex<Vec<wire::Decider>>,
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
fn clean_url(url: &str) -> Option<String> {
    let url = str::trim(url).trim_end_matches('/');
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

/// Why a server didn't answer, said after its name.
fn unreachable(url: &str, why: &str) -> String {
    let low = why.to_lowercase();
    if low.contains("refused") {
        say_with("model_providers.not_running", &[("url", url.into())])
    } else if low.contains("timed out") {
        say_with("model_providers.not_answering", &[("url", url.into())])
    } else {
        say_with(
            "model_providers.said",
            &[("url", url.into()), ("why", why.into())],
        )
    }
}

/// Why a decider refused, as its answer says it (its detail: text, or JSON shown as it is).
fn refusal(answer: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Refusal {
        #[serde(default, deserialize_with = "given::truthy_as")]
        detail: Option<given::Said>,
    }
    let given::Object(Refusal { detail }) = given::parse(answer)?;
    detail.map(|given::Said(why)| why)
}

/// The server's JSON answer (body: POSTed as JSON). Err(Unavailable) if it doesn't answer; Err(Refused) for a 4xx.
fn fetch<T: serde::de::DeserializeOwned>(
    url: &str,
    body: Option<&impl serde::Serialize>,
    timeout: Duration,
) -> Result<T, Failed> {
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
            .send(serde_json::to_vec(body).unwrap_or_default()),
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
        let text = refusal(&data).unwrap_or_else(|| status.canonical_reason().unwrap_or_default().to_owned());
        let code = status.as_u16();
        if (400..500).contains(&code) && ![404, 408, 429].contains(&code) {
            return Err(Failed::Refused(format!("{code}: {text}")));
        }
        return Err(Failed::Unavailable(unreachable(
            base,
            &format!("{code}: {text}"),
        )));
    }
    crate::given::parse(&data)
        .ok_or_else(|| Failed::Unavailable(say_with("deciders.not_decider", &[("url", base.into())])))
}

/// Whether entry's server answers as a decider now.
fn look(entry: &Entry, timeout: Duration) -> Status {
    let not_one = || Status {
        error: Some(say_with("deciders.not_decider", &[("url", (&entry.url).into())])),
        looked: true,
        ..Status::default()
    };
    let health: Health = match fetch(&format!("{}/health", entry.url), None::<&()>, timeout) {
        Ok(health) => health,
        Err(Failed::Unavailable(e) | Failed::Refused(e)) => return Status { error: Some(e), looked: true, ..Status::default() },
        Err(Failed::Blind) => unreachable!(),
    };
    if health.status.as_deref().is_some_and(|s| s != "ok") {
        return not_one();
    }
    let model = health.model.filter(|m| !m.is_empty()).or(health.checkpoint).filter(|m| !m.is_empty());
    Status { reachable: true, model: model.map(|m| cut(&m, 200)), error: None, vision: health.vision, looked: true }
}

/// A server's answers, by question, as the wire's Decisions (one that isn't one left out).
fn clean_answers(
    answers: BTreeMap<String, crate::given::Lenient<Option<wire::Decision>>>,
) -> BTreeMap<String, wire::Decision> {
    answers.into_iter().filter_map(|(name, a)| Some((name, a.0?))).collect()
}

impl Deciders {
    pub fn load(dir: &Path) -> Arc<Self> {
        #[derive(Deserialize)]
        struct Kept {
            id: String,
            #[serde(default)]
            name: Option<String>,
            url: String,
        }
        let path = dir.join(FILE);
        // (each read alone: one that isn't a decider left out)
        #[derive(Default, Deserialize)]
        struct All(#[serde(deserialize_with = "crate::given::each")] Vec<Kept>);
        let kept: All = std::fs::read(&path).ok().and_then(|t| crate::given::parse(&t)).unwrap_or_default();
        let mut entries = Vec::new();
        for e in kept.0 {
            if let (Some(url), true) = (clean_url(&e.url), id_ok(&e.id)) {
                let name = e.name.filter(|n| !n.is_empty()).unwrap_or_else(|| e.id.clone());
                entries.push(Entry { id: e.id, name: cut(&name, 64), url });
            }
        }
        Arc::new(Self {
            path,
            inner: Mutex::new(Inner {
                kept: entries,
                status: HashMap::new(),
            }),
            published: Mutex::new(Vec::new()),
        })
    }

    fn save(&self, kept: &[Entry]) -> std::io::Result<()> {
        crate::atomic::write_json(
            &self.path,
            kept,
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
        let low = str::trim(name).to_lowercase();
        self.entries()
            .into_iter()
            .find(|e| e.id == low || e.name.to_lowercase() == low)
    }

    fn add(&self, name: &str, url: &str) -> Result<Option<wire::Decider>, String> {
        let name = cut(str::trim(name), 64);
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
                return Err(say_with("deciders.taken", &[("name", name.into())]));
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

    fn remove(&self, id: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let was = inner.kept.len();
        inner.kept.retain(|e| e.id != id);
        inner.status.remove(id);
        if inner.kept.len() != was {
            self.save(&inner.kept)
                .map_err(|e| crate::state::os_text(&e, Some(&self.path)))?;
        }
        Ok(())
    }

    /// One of this host's looked at now: shown's, or None.
    fn test(&self, id: &str) -> Option<wire::Decider> {
        let e = self.entries().into_iter().find(|e| e.id == id)?;
        self.took(&e.id, look(&e, TIMEOUT));
        Some(self.shown(&e))
    }

    fn took(&self, id: &str, found: Status) {
        self.inner
            .lock()
            .unwrap()
            .status
            .insert(id.to_owned(), (found, Instant::now()));
    }

    fn shown(&self, e: &Entry) -> wire::Decider {
        let inner = self.inner.lock().unwrap();
        let st = inner.status.get(&e.id).map(|s| s.0.clone()).unwrap_or_default();
        wire::Decider {
            value: Some(e.id.clone()),
            id: e.id.clone(),
            name: Some(e.name.clone()),
            url: Some(Some(e.url.clone())),
            reachable: Some(st.reachable),
            model: Some(st.model),
            error: Some(st.error),
            ..Default::default()
        }
    }

    /// Every one of this host's, looked at again if it's MAX_AGE old (fresh: now), each at once on a thread of its own.
    pub fn listing(self: &Arc<Self>, fresh: bool) -> Vec<wire::Decider> {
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
    fn published_of(listed: &[wire::Decider]) -> Vec<wire::Decider> {
        listed
            .iter()
            .map(|d| wire::Decider {
                id: d.id.clone(),
                name: d.name.clone(),
                reachable: d.reachable,
                model: d.model.clone().flatten().filter(|m| !m.is_empty()).map(Some),
                error: d.error.clone().flatten().filter(|e| !e.is_empty()).map(Some),
                ..Default::default()
            })
            .collect()
    }

    /// Asked of entry's server: its model, answers and how long it took.
    fn decide(&self, entry: &Entry, ask: &wire::Decide) -> Result<wire::Decided, Failed> {
        /// What a decider's server is asked (System One's request).
        #[derive(serde::Serialize)]
        struct Asked<'a> {
            state: wire::DecideState,
            questions: &'a BTreeMap<String, wire::DecideQuestion>,
            #[serde(skip_serializing_if = "Option::is_none")]
            images: Option<&'a Vec<String>>,
        }
        let images = ask.images.as_ref().filter(|i| !i.is_empty());
        if images.is_some() {
            let looked = self.inner.lock().unwrap().status.get(&entry.id).is_some_and(|s| s.0.looked);
            if !looked {
                self.took(&entry.id, look(entry, TIMEOUT));
            }
            if self.inner.lock().unwrap().status.get(&entry.id).is_some_and(|s| s.0.vision == Some(false)) {
                return Err(Failed::Blind);
            }
        }
        let body = Asked {
            state: ask.state.clone().unwrap_or_else(|| wire::DecideState::String(String::new())),
            questions: &ask.questions,
            images,
        };
        let started = Instant::now();
        let got: Answered = match fetch(&format!("{}/v1/systemone", entry.url), Some(&body), DECIDE) {
            Ok(got) => got,
            Err(Failed::Unavailable(e)) => {
                self.took(&entry.id, Status { error: Some(e.clone()), ..Status::default() });
                return Err(Failed::Unavailable(e));
            }
            Err(other) => return Err(other),
        };
        let model = got.model.filter(|m| !m.is_empty());
        {
            let mut inner = self.inner.lock().unwrap();
            let was = inner.status.get(&entry.id).map(|s| s.0.clone()).unwrap_or_default();
            let now = Status { reachable: true, model: model.clone().or(was.model.clone()), error: None, ..was };
            inner.status.insert(entry.id.clone(), (now, Instant::now()));
        }
        let latency = got.latency_ms.unwrap_or_else(|| (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0);
        Ok(wire::Decided {
            model: Some(model.unwrap_or_default()),
            answers: Some(clean_answers(got.answers)),
            latency_ms: Some(number(latency)),
            ..Default::default()
        })
    }
}

/// A member's deciders as its record said them, cut to size.
pub(crate) fn from_record(said: &[wire::Decider]) -> Vec<wire::Decider> {
    said.iter()
        .take(MAX)
        .filter(|d| id_ok(&d.id))
        .map(|d| wire::Decider {
            id: d.id.clone(),
            name: Some(cut(d.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(&d.id), 64)),
            reachable: Some(d.reachable == Some(true)),
            model: d.model.clone().flatten().map(|m| Some(cut(&m, 200))),
            error: d.error.clone().flatten().map(|e| Some(cut(&e, 300))),
            ..Default::default()
        })
        .collect()
}

/// This host's deciders as they are now: the mesh told if that's news.
fn changed(host: &Host, listed: &[wire::Decider]) {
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
pub(crate) fn published(server: &Server) -> Vec<wire::Decider> {
    server.deciders.published.lock().unwrap().clone()
}

fn deciders_run(host: &Host, deciders: &Arc<Deciders>, asked: &wire::Deciders) -> wire::DecidersReply {
    use wire::DecidersWhat as W;
    let what = asked.what.unwrap_or_default();
    let (mut tested, mut failed) = (None, None);
    let done = match what {
        W::Add => deciders
            .add(asked.name.as_deref().unwrap_or_default(), asked.url.as_deref().unwrap_or_default())
            .map(|t| tested = t),
        W::Remove => deciders.remove(asked.id.as_deref().unwrap_or_default()),
        W::Test => {
            tested = asked.id.as_deref().and_then(|id| deciders.test(id));
            Ok(())
        }
        W::List => Ok(()),
    };
    if let Err(e) = done {
        failed = Some(e);
    }
    let own = deciders.listing(what == W::List);
    if what != W::List || failed.is_none() {
        changed(host, &own);
    }
    let server = host.lock().unwrap();
    let here = server.name().to_owned();
    let mut listed: Vec<wire::Decider> = own
        .into_iter()
        .map(|d| wire::Decider { host: Some(None), host_name: Some(Some(here.clone())), ..d })
        .collect();
    for (member, name, decs) in server.mesh.member_deciders(server.id(), &here) {
        listed.extend(decs.into_iter().map(|d| wire::Decider {
            value: Some(format!("{name}/{}", d.id)),
            host: Some(Some(member.clone())),
            host_name: Some(Some(name.clone())),
            url: Some(None),
            ..d
        }));
    }
    wire::DecidersReply {
        req: asked.req.clone(),
        what: Some(match what {
            W::List => wire::DecidersReplyWhat::List,
            W::Add => wire::DecidersReplyWhat::Add,
            W::Remove => wire::DecidersReplyWhat::Remove,
            W::Test => wire::DecidersReplyWhat::Test,
        }),
        deciders: Some(listed),
        tested,
        error: failed,
        ..Default::default()
    }
}

/// deciders: this host's (with their URLs), then the other members' as their records say; one added, removed or
/// tested first. On a thread of its own, as looks take a while.
pub(crate) fn op(host: &Host, answerer: Answerer, asked: &wire::Deciders) {
    let (host, asked) = (host.clone(), asked.clone());
    tokio::task::spawn_blocking(move || {
        let answer = deciders_run(&host, &host.fixed.deciders, &asked);
        let _ = answerer.send(answer);
    });
}


/// decide: asked of one of this host's deciders, or carried to the member that has it; decided either way
/// (unavailable: why it couldn't be asked).
pub(crate) fn decide(host: &Host, answerer: Answerer, asked: &wire::Decide) {
    let (host, asked) = (host.clone(), asked.clone());
    tokio::spawn(async move {
        let answer: baude_wire::Outgoing = match decide_run(&host, &asked).await {
            Ok(decided) => wire::Decided { req: asked.req.clone(), ..decided }.into(),
            Err(refusal) => crate::server::failed(asked.req.clone(), refusal).into(),
        };
        let _ = answerer.send(answer);
    });
}

/// decide's answer, or why it was refused (an error, not unavailable).
async fn decide_run(host: &Host, asked: &wire::Decide) -> Result<wire::Decided, String> {
    let name = asked.decider.clone().flatten().filter(|n| !n.trim().is_empty()).unwrap_or_default();
    let crate::ownwatch::Fixed { name: here, id: me, deciders, .. } = &host.fixed;
    let (member_name, which) =
        name.rsplit_once('/').map_or((String::new(), name.clone()), |(h, w)| (h.to_owned(), w.to_owned()));
    let unavailable = |decider: &str, host: &str, why: String| wire::Decided {
        decider: Some(decider.to_owned()),
        host: Some(host.to_owned()),
        unavailable: Some(why),
        ..Default::default()
    };
    let gone = |host_name: &str| say_with("deciders.host_gone", &[("host", host_name.into())]);
    if !member_name.is_empty() && member_name.to_lowercase() != here.to_lowercase() && member_name != *me {
        let member = {
            let server = host.lock().unwrap();
            server.mesh.member_named(me, here, &member_name)
        };
        let Some(member) = member else {
            return Ok(unavailable(&which, &member_name, gone(&member_name)));
        };
        let ask = wire::Decide {
            decider: Some(Some(which.clone())),
            state: Some(asked.state.clone().unwrap_or_else(|| wire::DecideState::String(String::new()))),
            questions: asked.questions.clone(),
            images: asked.images.clone().filter(|i| !i.is_empty()),
            ..Default::default()
        };
        let wait = Duration::from_secs(baude_wire::constants::SILENT_S as u64);
        return match crate::mesh::Mesh::ask_all(host, &member, &[ask], wait).await {
            Err(e) => Ok(unavailable(&which, &member_name, if e.is_empty() { gone(&member_name) } else { e })),
            Ok(mut got) => match got.pop() {
                Some(Ok(got)) => got.as_::<wire::Decided>().map_err(|e| format!("{member_name}'s decided isn't one: {e}")),
                Some(Err(e)) => Ok(unavailable(&which, &member_name, e)),
                None => Ok(unavailable(&which, &member_name, gone(&member_name))),
            },
        };
    }
    let (host, asked) = (host.clone(), asked.clone());
    let (here, deciders) = (here.clone(), deciders.clone());
    tokio::task::spawn_blocking(move || {
        let entry = if which.is_empty() { deciders.entries().into_iter().next() } else { deciders.find(&which) };
        let Some(entry) = entry else {
            let why = if which.is_empty() {
                say_with("deciders.none_here", &[("host", (&here).into())])
            } else {
                say_with("deciders.no_such", &[("host", (&here).into()), ("name", (&which).into())])
            };
            return Ok(unavailable(&which, &here, why));
        };
        let at = |e: &str| [("name", (&entry.name).into()), ("host", (&here).into()), ("why", e.into())];
        match deciders.decide(&entry, &asked) {
            Ok(got) => Ok(wire::Decided { decider: Some(entry.name.clone()), host: Some(here.clone()), ..got }),
            Err(Failed::Unavailable(e)) => {
                let listed = deciders.listing(false);
                changed(&host, &listed);
                Ok(unavailable(&entry.name, &here, say("deciders.unavailable", &at(&e))))
            }
            Err(Failed::Blind) => Err(say("deciders.blind", &at(""))),
            Err(Failed::Refused(e)) => Err(say("deciders.said", &at(&e))),
        }
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P519: a decider's id, its URL as given (its /v1/systemone taken off), whether it's on this machine, and the kept
    /// list read with what isn't a decider left out.
    #[test]
    fn deciders_are_kept_as_given_what_isnt_one_left_out() {
        assert_eq!(slug("Spam / Not spam?"), "spam-not-spam");
        assert_eq!(slug("!!!"), "decider");
        assert!(id_ok("spam-1") && !id_ok("Spam") && !id_ok("-x") && !id_ok(&"a".repeat(32)));
        assert_eq!(clean_url(" http://studio:8000/v1/systemone/ ").as_deref(), Some("http://studio:8000"));
        assert_eq!(clean_url("https://user@[::1]:9/v1").as_deref(), Some("https://user@[::1]:9"));
        assert_eq!(clean_url("ftp://x"), None);
        assert_eq!(clean_url("http://"), None);
        assert!(local("http://localhost:8000") && local("http://[::1]:1") && local("http://a.localhost"));
        assert!(!local("http://studio.lan:8000"));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE),
            serde_json::json!([
                {"id": "spam", "name": "Spam", "url": "http://localhost:8000/v1/systemone"},
                {"id": "Bad Id", "url": "http://localhost:1"},
                {"id": "nourl", "url": "nope"},
                {"id": "unnamed", "url": "http://h:2"},
                7
            ])
            .to_string(),
        )
        .unwrap();
        let d = Deciders::load(dir.path());
        let kept: Vec<(String, String, String)> = d.inner.lock().unwrap().kept.iter().map(|e| (e.id.clone(), e.name.clone(), e.url.clone())).collect();
        assert_eq!(
            kept,
            [("spam".into(), "Spam".into(), "http://localhost:8000".into()), ("unnamed".into(), "unnamed".into(), "http://h:2".into())]
        );
    }

    #[test]
    fn a_refusal_says_the_deciders_own_reason() {
        let why = |answer: &str| refusal(answer.as_bytes());
        assert_eq!(why(r#"{"detail": "not yours"}"#).as_deref(), Some("not yours"));
        assert_eq!(why(r#"{"detail": [{"msg": "too long"}]}"#).as_deref(), Some(r#"[{"msg":"too long"}]"#));
        for none in ["", "no", r#"["x"]"#, "{}", r#"{"detail": ""}"#, r#"{"detail": null}"#] {
            assert_eq!(why(none), None, "{none}");
        }
    }
}
