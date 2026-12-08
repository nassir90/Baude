//! The mesh's tools, for a Bot's agent and Meta's (baudelib/meshtools.py): through the chat's host process it reaches
//! every member of the mesh, as a head does, so its agent can see the hosts and their models, start a session on any
//! of them, read and write to the other chats there, run its tasks and call a host's wire operations. Each is called
//! by the agent as mcp__mesh__<tool>.

use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::{constants, types as wire};
use regex::Regex;
use serde_json::{Map, Value, json};

use super::{
    Error,
    client::{self, Channel, From, Where, said},
    field,
    mcp::{self, Cancel},
};
use crate::state::{now, text, truthy};

pub(crate) const NAME: &str = "mesh";
const WAIT_S: f64 = 600.0;
pub(crate) const WAIT_MAX_S: f64 = 3600.0;
const NOTIFY_S: f64 = 86400.0;
const TEXT_MAX: usize = 20000;
const BACK_S: f64 = 120.0;
const AGAIN_S: f64 = 2.0;
const SEARCH_LIMIT: i64 = 20;
const SEARCH_MAX: i64 = 200;
pub(crate) const IMAGES: &str = "_images";
const OWN_FIELDS: [&str; 5] = ["op", "req", "as", "as_meta", "as_agent"];
const TOOLS: &str = super::lists::MESH;
const TASK_DOCS: &str = include_str!("../../../../site/docs/tasks.md");
const RUN_HEAD: &str = "## The run: `baudetask`";

thread_local! {
    /// The tool call this thread runs: its cancellation (a request's channel shut once it's set).
    pub(crate) static CALL: RefCell<Option<Cancel>> = const { RefCell::new(None) };
}

type R<T> = Result<T, Error>;

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s.max(0.0))
}

/// The chat's reach into the mesh, through its host process.
#[derive(Clone)]
pub(crate) struct Mesh {
    pub from: From,
    pub local: Where,
    relay: Option<PathBuf>,
}

/// The Bot this agent's chat is of, as its host said as it started it (BAUDE_BOT_OF: {id, name, host}).
pub(crate) fn bot_lineage() -> Option<Value> {
    let got: Value =
        serde_json::from_str(&std::env::var("BAUDE_BOT_OF").unwrap_or_default()).ok()?;
    got["id"].is_string().then_some(got)
}

/// Text cut to TEXT_MAX characters, with how many more there were.
pub(crate) fn cut(parts: &[&str]) -> String {
    let text = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let n = text.chars().count();
    if n <= TEXT_MAX {
        return text;
    }
    format!(
        "{}\n(… {} more characters)",
        text.chars().take(TEXT_MAX).collect::<String>(),
        n - TEXT_MAX
    )
}

/// The input that says text to a session, from this chat (as), Meta (as_meta) or an agent outside the apps.
fn said_to(session: &str, text: &str, from: &From) -> Value {
    let mut msg = json!({"op": "input", "session": session, "req": 2});
    if let Some(me) = from.me.as_deref().filter(|m| !m.is_empty()) {
        msg["as"] = json!(me);
    }
    if from.meta {
        msg["as_meta"] = json!(true);
    }
    if let Some(agent) = from
        .agent
        .as_deref()
        .filter(|_| from.me.is_none() && !from.meta)
    {
        msg["as_agent"] = json!(agent);
    }
    msg["msg"] = json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}});
    msg
}

/// The tool a permission (or question) among msgs asks its user for.
fn asked_tool(msgs: &Value) -> Option<String> {
    msgs.as_array()?.iter().find_map(|m| {
        let r = if m.is_object() && m["type"] == "control_request" {
            &m["request"]
        } else {
            &Value::Null
        };
        (r["subtype"] == "can_use_tool").then(|| {
            if truthy(&r["tool_name"]) {
                crate::text::str_of(&r["tool_name"])
            } else {
                String::new()
            }
        })
    })
}

/// A transcript record as a chat's reader takes it: (who, text, a tool's call or result is in it, at).
fn said_of(rec: &Value) -> Option<(String, String, bool, Value)> {
    let who = rec["type"]
        .as_str()
        .filter(|t| matches!(*t, "user" | "assistant"))?;
    let content = &rec["message"]["content"];
    let blocks: Vec<&Value> = content
        .as_array()
        .map(|b| b.iter().filter(|x| x.is_object()).collect())
        .unwrap_or_default();
    let text = match content {
        Value::String(s) => s.clone(),
        _ => blocks
            .iter()
            .filter(|b| b["type"] == "text" && b["text"].as_str().is_some_and(|t| !t.is_empty()))
            .map(|b| b["text"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let tool = blocks
        .iter()
        .any(|b| b["type"] == "tool_use" || b["type"] == "tool_result");
    Some((
        who.to_owned(),
        text,
        tool,
        rec.get("timestamp").cloned().unwrap_or(Value::Null),
    ))
}

/// A message's text without the sender tag said_by put at its head (wire.unsaid).
fn unsaid(text: &str) -> &str {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"^<baude-sender((?: [a-z_]+="[^"<>]*")*)>[^<]*</baude-sender>(?:\n\n|\n|$)"#)
            .unwrap()
    });
    match re.find(text) {
        Some(m) => &text[m.end()..],
        None => text,
    }
}

fn epoch(iso: &Value) -> f64 {
    iso.as_str()
        .and_then(|s| s.replace('Z', "+00:00").parse::<jiff::Timestamp>().ok())
        .map_or(0.0, |t| t.as_millisecond() as f64 / 1000.0)
}

fn int_arg(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => crate::text::parse_int(s),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

/// Python's int(x or default).
fn int_or(v: &Value, default: f64) -> R<f64> {
    if !truthy(v) {
        return Ok(default);
    }
    int_arg(v)
        .map(|n| n as f64)
        .ok_or_else(|| Error::value(format!("invalid integer: {v}")))
}

impl Mesh {
    pub fn new(
        me: Option<String>,
        socket: Option<PathBuf>,
        meta: bool,
        agent: Option<String>,
    ) -> Self {
        let mut socket = socket;
        if socket.is_none() && me.is_none() && std::env::var_os("BAUDE_TASK_RUN").is_some() {
            socket = std::env::var("BAUDE_SOCKET")
                .ok()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
        }
        Mesh {
            from: From { me, meta, agent },
            local: Where::Local(socket.clone()),
            relay: socket,
        }
    }

    fn me(&self) -> Option<&str> {
        self.from.me.as_deref()
    }

    fn mesh(&self, host: &str) -> Where {
        Where::Mesh(host.to_owned(), self.relay.clone())
    }

    pub fn channel(&self, place: &Where) -> R<(Channel, Value)> {
        client::reach(place, secs(10.0), &self.from)
    }

    pub fn here(&self) -> R<HostSaid> {
        let (ch, info) = self.channel(&self.local)?;
        ch.close();
        Ok(said_of_host(info))
    }

    pub fn hosts(&self) -> R<Value> {
        let here = self.here()?;
        let models = |info: &HostSaid| -> Vec<String> { info.models.iter().filter_map(|m| m.value.clone()).collect() };
        // (the hosts tool's answer: a JSON list its caller reads)
        let mut out = vec![
            json!({"id": here.id, "name": here.name, "here": true, "reachable": true, "models": models(&here)}),
        ];
        let found: Vec<Value> = here
            .mesh
            .members
            .iter()
            .map(|m| json!({"id": m.id, "name": m.name, "here": false, "reachable": false, "models": []}))
            .collect();
        let gone: Vec<Value> = here
            .mesh
            .gone
            .iter()
            .map(|m| json!({"id": m.id, "name": m.name, "here": false, "reachable": false, "models": [],
                "error": "out of reach now (restarting, say)"}))
            .collect();
        let found: Vec<Arc<Mutex<Value>>> =
            found.into_iter().map(|e| Arc::new(Mutex::new(e))).collect();
        let threads: Vec<_> = found
            .iter()
            .filter(|e| truthy(&e.lock().unwrap()["id"]))
            .map(|entry| {
                let (entry, mesh) = (entry.clone(), self.clone());
                std::thread::spawn(move || {
                    let id = crate::text::str_of(&entry.lock().unwrap()["id"]);
                    match mesh.channel(&mesh.mesh(&id)) {
                        Ok((ch, info)) => {
                            ch.close();
                            let mut e = entry.lock().unwrap();
                            e["reachable"] = json!(true);
                            e["models"] = json!(models(&said_of_host(info)));
                        }
                        Err(err) => entry.lock().unwrap()["error"] = json!(err.text),
                    }
                })
            })
            .collect();
        let end = Instant::now() + secs(30.0);
        for t in threads {
            while !t.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        out.extend(found.iter().map(|e| e.lock().unwrap().clone()));
        out.extend(gone);
        Ok(Value::Array(out))
    }

    pub fn subscriptions(&self, a: &Value) -> R<Value> {
        let places = self.places(text(&a["host"]))?;
        let out: Vec<Arc<Mutex<Value>>> = places
            .iter()
            .map(|(i, n, _)| Arc::new(Mutex::new(json!({"host": i, "host_name": n}))))
            .collect();
        let threads: Vec<_> = out
            .iter()
            .zip(places.iter())
            .map(|(entry, (_, _, place))| {
                let (entry, mesh, place) = (entry.clone(), self.clone(), place.clone());
                std::thread::spawn(move || {
                    let got = (|| -> R<Value> {
                        let (ch, info) = mesh.channel(&place)?;
                        ch.close();
                        let accounts = mesh.request(&place, json!({"op": "accounts", "what": "list"}), 30.0)?;
                        Ok(json!({"host": info["id"], "host_name": info["name"], "subscriptions": subscriptions_of(&info, &accounts)?}))
                    })();
                    let mut e = entry.lock().unwrap();
                    match got {
                        Ok(got) => {
                            for (k, v) in got.as_object().unwrap() {
                                e[k] = v.clone();
                            }
                        }
                        Err(err) => e["error"] = json!(err.text),
                    }
                })
            })
            .collect();
        let end = Instant::now() + secs(30.0);
        for t in threads {
            while !t.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(Value::Array(
            out.iter().map(|e| e.lock().unwrap().clone()).collect(),
        ))
    }

    /// [(its id, its name, where it is)] for a host, or for every reachable one, this one first.
    pub fn places(&self, host: Option<&str>) -> R<Vec<(Value, Value, Where)>> {
        if let Some(host) = host.filter(|h| !h.is_empty()) {
            let place = self.where_(Some(host))?;
            return Ok(vec![(
                place.host().map_or(Value::Null, |h| json!(h)),
                json!(host),
                place,
            )]);
        }
        let listed = self.hosts()?;
        let listed = listed.as_array().unwrap();
        let here = listed
            .iter()
            .find(|h| h["here"] == true)
            .cloned()
            .unwrap_or(json!({}));
        let mut out = vec![(here["id"].clone(), here["name"].clone(), self.local.clone())];
        for h in listed {
            if h["here"] != true && h["reachable"] == true {
                out.push((
                    h["id"].clone(),
                    h["name"].clone(),
                    self.mesh(&crate::text::str_of(&h["id"])),
                ));
            }
        }
        Ok(out)
    }

    /// Where a host is, by its id or name; this one for none.
    pub fn where_(&self, host: Option<&str>) -> R<Where> {
        let Some(host) = host.filter(|h| !h.is_empty()) else {
            return Ok(self.local.clone());
        };
        let here = self.here()?;
        if here.id == host || here.name.as_deref() == Some(host) {
            return Ok(self.local.clone());
        }
        let view = &here.mesh;
        for m in view.members.iter().chain(&view.gone).chain(&view.links) {
            if let Some(id) = m.id.as_deref().filter(|id| !id.is_empty())
                && (id == host || m.name.as_deref() == Some(host))
                && !view.inactive.iter().any(|i| i == id)
            {
                return Ok(self.mesh(id));
            }
        }
        Err(Error::value(format!(
            "no host {host:?} in the mesh: hosts lists them"
        )))
    }

    /// (channel, info), tried every AGAIN_S till end: a host restarting is back in a while.
    fn again(&self, place: &Where, end: Instant) -> R<(Channel, Value)> {
        loop {
            match self.channel(place) {
                Ok(got) => return Ok(got),
                Err(e) => {
                    if Instant::now() + secs(AGAIN_S) > end {
                        return Err(Error::os(e.text));
                    }
                }
            }
            std::thread::sleep(secs(AGAIN_S));
        }
    }

    /// The host where is, as a reply names it: {host, host_name}.
    pub(crate) fn named(&self, place: &Where) -> Value {
        let Ok(here) = self.here() else {
            return json!({"host": place.host(), "host_name": null});
        };
        let Some(host) = place.host() else {
            return json!({"host": here.id, "host_name": here.name});
        };
        let name = here.mesh.members.iter().chain(&here.mesh.gone).find(|m| m.id.as_deref() == Some(host)).and_then(|m| m.name.clone());
        json!({"host": host, "host_name": name})
    }

    pub fn call_op(&self, a: &Value) -> R<Value> {
        let op = text(&a["op"])
            .map(str::trim)
            .filter(|o| !o.is_empty())
            .ok_or_else(|| Error::value("call_op needs an op"))?;
        let mut msg = json!({"op": op});
        for (k, v) in a["args"].as_object().into_iter().flatten() {
            if !OWN_FIELDS.contains(&k.as_str()) {
                msg[k] = v.clone();
            }
        }
        let timeout = a["timeout_s"]
            .as_i64()
            .filter(|t| *t > 0 && *t <= 600 && !a["timeout_s"].is_boolean())
            .map_or(30.0, |t| t as f64);
        let got = self.request(&self.where_(text(&a["host"]))?, msg, timeout)?;
        if got["op"] == "error" {
            let s = said(&got);
            return Err(Error::value(if s.is_empty() {
                "the host said no".into()
            } else {
                s
            }));
        }
        let mut out = got;
        out.as_object_mut().unwrap().shift_remove("req");
        Ok(out)
    }

    pub fn request(&self, place: &Where, msg: Value, timeout: f64) -> R<Value> {
        let (ch, _) = self.channel(place)?;
        let ch = Arc::new(ch);
        let done = Arc::new(AtomicBool::new(false));
        if let Some(cancel) = CALL.with(|c| c.borrow().clone()) {
            let (ch, done) = (ch.clone(), done.clone());
            std::thread::spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    if cancel.load(Ordering::SeqCst) {
                        ch.shutdown();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
        }
        let result = (|| {
            ch.set_timeout(Some(secs(timeout)));
            let mut msg = msg;
            msg["req"] = json!(1);
            ch.send(&msg);
            while let Some(r) = ch.reply() {
                if r["req"] == 1 {
                    if r["op"] == "error" {
                        return Err(Error::value(said(&r)));
                    }
                    return Ok(r);
                }
            }
            Err(Error::os(
                "lost the connection to the host before it answered",
            ))
        })();
        done.store(true, Ordering::SeqCst);
        ch.close();
        result
    }

}

/// What the tools read of a host's Info (its hello's): read leniently, each list item by item, as a host a version
/// apart may say more or less.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct HostSaid {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "each")]
    pub models: Vec<Named>,
    #[serde(default)]
    pub mesh: MeshSaid,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct MeshSaid {
    #[serde(default, deserialize_with = "each")]
    pub members: Vec<Named>,
    #[serde(default, deserialize_with = "each")]
    pub gone: Vec<Named>,
    #[serde(default, deserialize_with = "each")]
    pub links: Vec<Named>,
    #[serde(default, deserialize_with = "each")]
    pub inactive: Vec<String>,
}

/// A member, a link or a model as a host names it.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct Named {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
}

/// A list, those of its items that are what it holds (null or not a list: none).
fn each<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    let raw: Option<Vec<Value>> = serde::Deserialize::deserialize(d).unwrap_or(None);
    Ok(raw.unwrap_or_default().into_iter().filter_map(|x| serde_json::from_value(x).ok()).collect())
}

fn said_of_host(info: Value) -> HostSaid {
    serde_json::from_value(info).unwrap_or_default()
}

/// What a listed chat's called: its Bot's name, else its title (None for one with neither).
pub(crate) fn chat_name(s: &wire::Session) -> Option<String> {
    s.bot
        .clone()
        .flatten()
        .map(|b| b.name)
        .filter(|n| !n.is_empty())
        .or_else(|| s.title.clone().flatten().filter(|t| !t.is_empty()))
}

impl Mesh {
    /// A typed request of a host's, answered as its reply's type (its error refused).
    pub fn ask_as<Q: baude_wire::Message, A: serde::de::DeserializeOwned>(&self, place: &Where, q: Q, timeout: f64) -> R<A> {
        let got = self.request(place, serde_json::to_value(q).map_err(|e| Error::value(e.to_string()))?, timeout)?;
        serde_json::from_value(got).map_err(|e| Error::value(format!("the host's answer wasn't as expected: {e}")))
    }

    /// A host's chats, archived ones too.
    pub fn sessions(&self, place: &Where) -> R<Vec<wire::Session>> {
        let got: wire::Sessions =
            self.ask_as(place, wire::Subscribe { archived: Some(true), ..Default::default() }, 30.0)?;
        Ok(got.sessions.unwrap_or_default())
    }

    /// (where, its listing) for a session, on host or wherever it is (bots: a Bot's name too).
    fn find(&self, session: &str, host: Option<&str>, bots: bool) -> R<(Where, wire::Session)> {
        let key = session.trim().to_lowercase();
        let mut named = Vec::new();
        for (_, _, place) in self.places(host)? {
            let listed = match self.sessions(&place) {
                Ok(listed) => listed,
                Err(e) if host.is_some_and(|h| !h.is_empty()) => return Err(e),
                Err(_) => continue,
            };
            for s in listed {
                if s.id == session {
                    return Ok((place, s));
                }
                let bot = s.bot.clone().flatten();
                if bots && bot.is_some_and(|b| b.name.trim().to_lowercase() == key) {
                    named.push((place.clone(), s));
                }
            }
        }
        if named.len() == 1 {
            return Ok(named.pop().unwrap());
        }
        if !named.is_empty() {
            return Err(Error::value(format!(
                "{} Bots are called {session}: give its session id, or its host (chats lists them, bots: true)",
                named.len()
            )));
        }
        let what = if bots { "Bot" } else { "chat" };
        let place = match host.filter(|h| !h.is_empty()) {
            Some(h) => format!("on {h}"),
            None => "in the mesh".into(),
        };
        Err(Error::value(format!(
            "no {what} {session} {place}: chats lists them{}",
            if bots { " (bots: true)" } else { "" }
        )))
    }

    /// text sent to a session, from this chat; its answer waited for, unless not wait.
    fn ask(
        &self,
        place: &Where,
        session: &str,
        text: &str,
        wait: bool,
        timeout_s: f64,
        title: Value,
        notify: bool,
    ) -> R<Value> {
        let (ch, _) = self.channel(place)?;
        let ch = Arc::new(ch);
        let prepared = (|| -> R<(bool, u64, Value)> {
            ch.send(&json!({"op": "attach", "session": session, "live": true, "answers": false, "req": 1}));
            let got = ch.reply();
            let Some(got) = got.filter(|g| g["op"] == "attached") else {
                return Err(Error::value("the host didn't answer"));
            };
            ch.keep_alive();
            let busy = got["session"]["state"] == "working";
            let offset = if wait || notify {
                let t = self.request(
                    place,
                    json!({"op": "transcript", "session": session, "offset": 0, "limit": 1}),
                    30.0,
                )?;
                field(&t, "size")?.as_u64().unwrap_or(0)
            } else {
                0
            };
            let sent = said_to(session, text, &self.from);
            ch.send(&sent);
            Ok((busy, offset, sent))
        })();
        let (busy, offset, sent) = match prepared {
            Ok(p) => p,
            Err(e) => {
                ch.close();
                return Err(match e.text.as_str() {
                    "the host didn't answer" => e,
                    _ => e,
                });
            }
        };
        self.answer(
            Some(ch),
            place,
            session,
            wait,
            timeout_s,
            Answer {
                skip: if busy { 1 } else { 0 },
                req: Some(sent),
                text: Some(text.to_owned()),
                kind: "chat",
                offset,
                title,
                notify,
                ..Answer::default()
            },
        )
    }

    /// The turn's answer, read off ch (attached, live), or as far as it got (meshtools.Mesh._answer).
    fn answer(
        &self,
        ch: Option<Arc<Channel>>,
        place: &Where,
        session: &str,
        wait: bool,
        timeout_s: f64,
        a: Answer,
    ) -> R<Value> {
        let Answer {
            mut skip,
            mut req,
            text,
            kind,
            offset,
            end,
            title,
            notify,
            asks,
            mut skip_first,
            kept,
        } = a;
        let host = place.host().map(str::to_owned);
        let sent = |more: Value, skip: i64| -> Value {
            let notified = notify
                && self.waiting(
                    host.as_deref(),
                    session,
                    kind,
                    text.as_deref(),
                    offset,
                    now() + NOTIFY_S,
                    false,
                    &title,
                    true,
                    Some(uuid::Uuid::new_v4().to_string()),
                    Some(skip),
                );
            let mut out = json!({"session": session, "sent": true});
            for (k, v) in more.as_object().into_iter().flatten() {
                out[k] = v.clone();
            }
            if notified {
                out["notify"] = json!(true);
            }
            out
        };
        if !wait && req.is_none() {
            if let Some(ch) = &ch {
                ch.close();
            }
            return Ok(sent(json!({}), skip));
        }
        let timeout_s = if timeout_s > 0.0 { timeout_s } else { WAIT_S };
        let end = end
            .unwrap_or_else(|| Instant::now() + secs(5f64.max(timeout_s.trunc().min(WAIT_MAX_S))));
        let until = || now() + end.saturating_duration_since(Instant::now()).as_secs_f64();
        let told = wait
            && !kept
            && self.waiting(
                host.as_deref(),
                session,
                kind,
                text.as_deref(),
                offset,
                until(),
                false,
                &title,
                false,
                None,
                None,
            );
        let again = req.clone();
        let mut ch = ch;
        let mut said: Vec<String> = Vec::new();
        let result = (|| -> R<Value> {
            loop {
                if ch.is_none() {
                    if !wait {
                        return Ok(sent(json!({"lost": true}), skip));
                    }
                    let back = end.min(Instant::now() + secs(BACK_S));
                    let (c, got) = match self.reattach(place, session, back) {
                        Ok(r) => r,
                        Err(why) => {
                            return Ok(
                                json!({"session": session, "answer": null, "lost": true, "said_so_far": cut_owned(&said), "error": why}),
                            );
                        }
                    };
                    let c = Arc::new(c);
                    let s = got["session"].clone();
                    let stopped = truthy(&s["cut"]);
                    let working =
                        matches!(s["state"].as_str(), Some("working" | "waiting")) && !stopped;
                    let chat = self.chat(place, session, text.as_deref(), offset);
                    if chat.asked {
                        req = None;
                        if stopped && !chat.next {
                            c.close();
                            return Ok(
                                json!({"session": session, "host": host, "answer": null, "said_so_far": cut(&[&chat.said]),
                                "interrupted": "Its host process restarted as it worked, which stopped it at this turn. To carry it on, message_chat it (this session); read_chat shows how far it got."}),
                            );
                        }
                        if chat.next || !working {
                            c.close();
                            return Ok(
                                json!({"session": session, "answer": cut(&[&chat.answer]), "error": false}),
                            );
                        }
                        if asks && let Some(tool) = asked_tool(&got["asks"]) {
                            c.close();
                            return Ok(
                                json!({"session": session, "answer": null, "asking": tool, "said_so_far": cut(&[&chat.said])}),
                            );
                        }
                        skip = 0;
                        said.clear();
                    } else if stopped && text.is_some() {
                        let r = again.clone().unwrap_or_else(|| {
                            said_to(session, text.as_deref().unwrap(), &self.from)
                        });
                        c.send(&r);
                        req = Some(r);
                        skip = 0;
                        said.clear();
                    } else {
                        skip = skip_first.unwrap_or(if working { 1 } else { 0 });
                        said.clear();
                    }
                    skip_first = None;
                    ch = Some(c);
                }
                let c = ch.as_ref().unwrap().clone();
                c.set_timeout(Some(secs(constants::SILENT_S as f64)));
                while let Some(msg) = c.read() {
                    if Instant::now() > end {
                        return Ok(
                            json!({"session": session, "answer": null, "still_working": true, "said_so_far": cut_owned(&said)}),
                        );
                    }
                    if msg["op"] == "exited" && msg["session"] == session {
                        return Ok(
                            json!({"session": session, "answer": null, "exited": msg.get("code").cloned().unwrap_or(Value::Null),
                            "said_so_far": cut_owned(&said)}),
                        );
                    }
                    if let Some(r) = &req
                        && msg["req"] == r["req"]
                    {
                        if msg["op"] == "error" {
                            let s = client::said(&msg);
                            return Err(Error::value(if s.is_empty() {
                                "the host didn't take it".into()
                            } else {
                                s
                            }));
                        }
                        req = None;
                        if !wait {
                            return Ok(sent(json!({}), skip));
                        }
                        continue;
                    }
                    if msg["op"] != "claude" || msg["session"] != session {
                        continue;
                    }
                    let m = if msg["msg"].is_object() {
                        msg["msg"].clone()
                    } else {
                        json!({})
                    };
                    if asks
                        && skip == 0
                        && let Some(tool) = asked_tool(&json!([m]))
                    {
                        return Ok(
                            json!({"session": session, "answer": null, "asking": tool, "said_so_far": cut_owned(&said)}),
                        );
                    }
                    if m["type"] == "assistant" {
                        for b in m["message"]["content"].as_array().into_iter().flatten() {
                            if b.is_object() && b["type"] == "text" && truthy(&b["text"]) {
                                said.push(crate::text::str_of(&b["text"]));
                            }
                        }
                    } else if m["type"] == "result" && skip > 0 {
                        skip -= 1;
                        said.clear();
                    } else if m["type"] == "result" {
                        let answer = match &m["result"] {
                            Value::String(s) => s.clone(),
                            _ => said.join("\n"),
                        };
                        return Ok(
                            json!({"session": session, "answer": cut(&[&answer]), "error": truthy(&m["is_error"])}),
                        );
                    }
                }
                c.close();
                ch = None;
            }
        })();
        if let Some(c) = &ch {
            c.close();
        }
        if told {
            self.waiting(
                host.as_deref(),
                session,
                kind,
                text.as_deref(),
                offset,
                until(),
                true,
                &title,
                false,
                None,
                None,
            );
        }
        result
    }

    /// (channel, attached) for a session whose host went, once it's back; Err(what's wrong) if it isn't.
    fn reattach(
        &self,
        place: &Where,
        session: &str,
        end: Instant,
    ) -> Result<(Channel, Value), String> {
        loop {
            let (ch, _info) = match self.again(place, end) {
                Ok(got) => got,
                Err(e) => {
                    return Err(format!(
                        "lost the connection to its host, and it didn't come back in time: {}",
                        e.text
                    ));
                }
            };
            ch.set_timeout(Some(secs(30.0)));
            ch.send(&json!({"op": "attach", "session": session, "live": true, "answers": false, "req": 1}));
            let got = ch.reply();
            if let Some(got) = got.as_ref().filter(|g| g["op"] == "attached") {
                let ch = Arc::new(ch);
                ch.keep_alive();
                let ch = Arc::try_unwrap(ch).unwrap_or_else(|_| unreachable!("a fresh channel"));
                return Ok((ch, got.clone()));
            }
            ch.close();
            let error = got.map(|g| said(&g)).unwrap_or_default();
            if !error.is_empty() && !error.contains("host process is stopping") {
                return Err(error);
            }
            if Instant::now() + secs(AGAIN_S) > end {
                return Err(
                    "lost the connection to its host, and it didn't come back in time".into(),
                );
            }
            std::thread::sleep(secs(AGAIN_S));
        }
    }

    /// This chat's host told what its agent waits on, or that it's done (waits_on). Told: true.
    #[allow(clippy::too_many_arguments)]
    fn waiting(
        &self,
        host: Option<&str>,
        session: &str,
        kind: &str,
        text: Option<&str>,
        offset: u64,
        until: f64,
        done: bool,
        title: &Value,
        notify: bool,
        key: Option<String>,
        skip: Option<i64>,
    ) -> bool {
        let Some(me) = self.me().filter(|m| !m.is_empty()) else {
            return false;
        };
        let mut on =
            json!({"host": host, "session": session, "kind": kind, "text": text, "offset": offset});
        if !title.is_null() {
            on["title"] = title.clone();
        }
        if notify {
            on["notify"] = json!(true);
        }
        if let Some(key) = key.filter(|k| !k.is_empty()) {
            on["key"] = json!(key);
        }
        if let Some(skip) = skip {
            on["skip"] = json!(skip);
        }
        on["until"] = serde_json::Value::from(until);
        self.request(
            &self.local,
            json!({"op": "waits_on", "session": me, "done": done, "on": on}),
            10.0,
        )
        .is_ok()
    }

    pub fn start_session(&self, a: &Value) -> R<Value> {
        let prompt = crate::text::str_of(&field(a, "prompt")?);
        let title = if truthy(&a["title"]) {
            crate::text::str_of(&a["title"])
        } else {
            crate::text::words(&prompt)
                .join(" ")
                .chars()
                .take(60)
                .collect()
        };
        let mut params = json!({"op": "start", "prompt": prompt, "title": title,
            "mode": if truthy(&a["mode"]) { a["mode"].clone() } else { json!("auto") },
            "attach": true, "answers": false, "start_key": uuid::Uuid::new_v4().to_string(), "req": 1});
        for k in ["model", "cwd", "browser_profile"] {
            if truthy(&a[k]) {
                params[k] = a[k].clone();
            }
        }
        if let Some(bot_of) = bot_lineage() {
            params["bot_of"] = bot_of;
        }
        if a.get("account").is_some_and(|v| !v.is_null()) {
            params["account"] = a["account"].clone();
        }
        let place = self.where_(text(&a["host"]))?;
        let wait = a.get("wait").is_none_or(truthy);
        let timeout_s = if truthy(&a["timeout_s"]) {
            int_or(&a["timeout_s"], WAIT_S)?
        } else {
            WAIT_S
        };
        let notify = a["notify"] != false;
        if let Some(me) = self.me().filter(|m| !m.is_empty()) {
            params["spawned_by"] = json!(me);
            params["as"] = json!(me);
        } else if self.from.meta {
            params["as_meta"] = json!(true);
        } else {
            let (bot, run, token) = (
                std::env::var("BAUDE_SPAWNED_BY").ok(),
                std::env::var("BAUDE_TASK_RUN").ok(),
                std::env::var("BAUDE_TASK_TOKEN").ok(),
            );
            if let Some(bot) = bot.filter(|b| crate::state::id(&json!(b)).is_some()) {
                params["spawned_by"] = json!(bot);
                if place == self.local
                    && let (Some(run), Some(token)) = (
                        run.filter(|r| !r.is_empty()),
                        token.filter(|t| !t.is_empty()),
                    )
                {
                    params["task_run"] = json!({"run": run, "token": token});
                }
            }
        }
        let named = self.named(&place);
        let end = Instant::now() + secs(BACK_S);
        let mut dropped = false;
        let title = params["title"].clone();
        loop {
            let (ch, _) = match self.again(&place, end) {
                Ok(got) => got,
                Err(e) => {
                    let who = text(&a["host"])
                        .filter(|h| !h.is_empty())
                        .unwrap_or("this host");
                    return Err(Error::os(format!(
                        "{who} wasn't reached within {} s: {}",
                        BACK_S as i64, e.text
                    )));
                }
            };
            if dropped && let Some(sid) = self.started(&place, &params["start_key"]) {
                ch.close();
                let got = self.answer(
                    None,
                    &place,
                    &sid,
                    wait,
                    timeout_s,
                    Answer {
                        text: Some(prompt.clone()),
                        title: title.clone(),
                        notify,
                        ..Answer::default()
                    },
                )?;
                return Ok(merged(got, &named));
            }
            ch.set_timeout(Some(secs(60.0)));
            ch.send(&params);
            let mut r = None;
            while let Some(got) = ch.reply() {
                if got["req"] == 1 {
                    r = Some(got);
                    break;
                }
            }
            if let Some(r) = r.as_ref().filter(|r| r["op"] != "error") {
                let ch = Arc::new(ch);
                ch.keep_alive();
                let sid = crate::text::str_of(&r["session"]["id"]);
                let got = self.answer(
                    Some(ch),
                    &place,
                    &sid,
                    wait,
                    timeout_s,
                    Answer {
                        text: Some(prompt.clone()),
                        title: title.clone(),
                        notify,
                        ..Answer::default()
                    },
                )?;
                return Ok(merged(got, &named));
            }
            ch.close();
            if let Some(r) = &r
                && !or_empty(&r["error"]).contains("host process is stopping")
            {
                let s = said(r);
                return Err(Error::value(if s.is_empty() {
                    "the host didn't take it".into()
                } else {
                    s
                }));
            }
            dropped |= r.is_none();
            if Instant::now() + secs(AGAIN_S) > end {
                return Err(Error::os(format!(
                    "lost the connection to its host while the subagent was starting, and it didn't come back within {} s",
                    BACK_S as i64
                )));
            }
            std::thread::sleep(secs(AGAIN_S));
        }
    }

    fn started(&self, place: &Where, key: &Value) -> Option<String> {
        self.sessions(place)
            .ok()?
            .into_iter()
            .find(|s| key.as_str().is_some_and(|k| s.start_key.clone().flatten().as_deref() == Some(k)))
            .map(|s| s.id)
    }

    /// (where, session id) of the Bot a tool's for.
    fn bot_at(&self, a: &Value) -> R<(Where, String)> {
        let (lineage, sid) = (bot_lineage(), text(&a["session"]).filter(|s| !s.is_empty()));
        if let Some(lineage) = &lineage
            && sid.is_none_or(|s| lineage["id"] == s)
        {
            return Ok((
                self.where_(text(&lineage["host"]))?,
                crate::text::str_of(&lineage["id"]),
            ));
        }
        if sid.is_none() || sid == self.me() {
            let me = self
                .me()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| Error::value("which Bot's? (session)"))?;
            return Ok((self.local.clone(), me.to_owned()));
        }
        let (place, found) = self.find(sid.unwrap(), text(&a["host"]), true)?;
        Ok((place, found.id))
    }

    fn bot_docs(&self, a: &Value) -> R<Value> {
        let (place, sid) = self.bot_at(a)?;
        let mut msg = json!({"op": "bot_docs", "session": sid, "action": field(a, "action")?});
        for key in ["path", "text"] {
            if let Some(v) = a.get(key) {
                msg[key] = v.clone();
            }
        }
        let got = self.request(&place, msg, 30.0)?;
        Ok(pick(&got, &["entries", "path", "text"]))
    }

    fn tasks(&self, a: &Value) -> R<Value> {
        let (place, sid) = self.bot_at(a)?;
        field(
            &self.request(&place, json!({"op": "tasks", "session": sid}), 30.0)?,
            "tasks",
        )
    }

    fn task(&self, a: &Value) -> R<Value> {
        let (place, sid) = self.bot_at(a)?;
        let got = self.request(
            &place,
            json!({"op": "task", "session": sid, "id": field(a, "id")?, "script": true}),
            30.0,
        )?;
        Ok(
            json!({"task": field(&got, "task")?, "runs": if truthy(&got["runs"]) { got["runs"].clone() } else { json!([]) }}),
        )
    }

    fn set_task(&self, a: &Value) -> R<Value> {
        let (place, sid) = self.bot_at(a)?;
        if truthy(&a["delete"]) {
            let id = if truthy(&a["id"]) {
                a["id"].clone()
            } else {
                json!("")
            };
            self.request(
                &place,
                json!({"op": "tasks", "session": sid, "delete": id}),
                30.0,
            )?;
            return Ok(json!({"deleted": a.get("id").cloned().unwrap_or(Value::Null)}));
        }
        let keys = [
            "id",
            "name",
            "runtime",
            "script",
            "form",
            "triggers",
            "variables",
            "bindings",
            "notify_failure",
            "notify_exit",
            "timeout_s",
            "paused",
            "stop_on",
        ];
        let mut task = pick(a, &keys);
        if truthy(&a["id"]) {
            let old = field(
                &self.request(
                    &place,
                    json!({"op": "task", "session": sid, "id": a["id"]}),
                    30.0,
                )?,
                "task",
            )?;
            let mut merged = Map::new();
            for k in &keys[1..] {
                if *k != "script" {
                    merged.insert((*k).into(), old.get(*k).cloned().unwrap_or(Value::Null));
                }
            }
            for (k, v) in task.as_object().unwrap() {
                merged.insert(k.clone(), v.clone());
            }
            task = Value::Object(merged);
        }
        let got = self.request(
            &place,
            json!({"op": "tasks", "session": sid, "set": task}),
            30.0,
        )?;
        let saved = got.get("saved").cloned().unwrap_or(Value::Null);
        field(&got, "tasks")?
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["id"] == saved)
            .cloned()
            .ok_or_else(|| Error::value("saved task not found in reply"))
    }

    fn run_task(&self, a: &Value, once: Option<Value>) -> R<Value> {
        let (place, sid) = self.bot_at(a)?;
        let own = Some(sid.as_str()) == self.me()
            || bot_lineage().is_some_and(|l| l["id"] == sid.as_str());
        let wait = match a.get("wait") {
            Some(w) => *w == true,
            None => !own || once.is_some(),
        };
        let mut msg = json!({"op": "run_task", "session": sid});
        match &once {
            Some(once) => {
                for (k, v) in once.as_object().unwrap() {
                    msg[k] = v.clone();
                }
            }
            None => msg["id"] = field(a, "id")?,
        }
        if truthy(&a["stop_on"]) && once.is_none() {
            msg["stop_on"] = a["stop_on"].clone();
        }
        msg["inputs"] = if truthy(&a["inputs"]) {
            a["inputs"].clone()
        } else {
            json!({})
        };
        msg["waited"] = json!(own && wait);
        let run = field(&self.request(&place, msg, 30.0)?, "run")?;
        let end = Instant::now() + secs(WAIT_MAX_S);
        while wait && Instant::now() < end {
            let got = self.task_run_of(&place, &sid, &run["id"], false)?;
            let status = &got["run"]["status"];
            if !(status == "running" || status == "asking") || own && status == "asking" {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        self.task_run_of(&place, &sid, &run["id"], true)
    }

    fn task_run_of(&self, place: &Where, sid: &str, run: &Value, pictures: bool) -> R<Value> {
        let got = self.request(
            place,
            json!({"op": "task_run", "session": sid, "run": run, "pictures": pictures}),
            30.0,
        )?;
        let or_list = |k: &str| {
            if truthy(&got[k]) {
                got[k].clone()
            } else {
                json!([])
            }
        };
        Ok(json!({"run": field(&got, "run")?, "log": or_list("log"), IMAGES: or_list("pictures")}))
    }

    fn task_sdk(&self, a: &Value) -> R<Value> {
        let text = TASK_DOCS;
        let mut starts: Vec<usize> = Vec::new();
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            if line.starts_with("## ") {
                starts.push(at);
            }
            at += line.len();
        }
        let intro = &text[..starts.first().copied().unwrap_or(text.len())];
        let sections: Vec<&str> = starts
            .iter()
            .enumerate()
            .map(|(i, &s)| &text[s..starts.get(i + 1).copied().unwrap_or(text.len())])
            .collect();
        let heading = |p: &str| p.lines().next().unwrap_or_default()[3..].to_owned();
        let heads = sections
            .iter()
            .map(|p| format!("- {}", heading(p)))
            .collect::<Vec<_>>()
            .join("\n");
        let topic = a["topic"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        if topic.is_empty() {
            let run: String = sections
                .iter()
                .filter(|p| p.starts_with(RUN_HEAD))
                .copied()
                .collect();
            return Ok(json!(format!(
                "{intro}{run}## Sections\n\nAsk for one by a word of its heading, or a call's name:\n\n{heads}\n"
            )));
        }
        let found: String = sections
            .iter()
            .filter(|p| {
                p.lines()
                    .next()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&topic)
                    || p.lines()
                        .any(|l| l.starts_with("### ") && l.to_lowercase().contains(&topic))
            })
            .copied()
            .collect();
        if found.is_empty() {
            return Ok(json!(format!(
                "No section of the SDK's reference is about {topic:?}. Its sections:\n\n{heads}\n"
            )));
        }
        Ok(json!(found))
    }

    fn answer_task(&self, a: &Value) -> R<Value> {
        let (place, sid) = self.bot_at(a)?;
        let mut msg = json!({"op": "answer_task", "session": sid, "run": field(a, "run")?});
        for k in ["answer", "text"] {
            if let Some(v) = a.get(k) {
                msg[k] = v.clone();
            }
        }
        Ok(pick(
            &self.request(&place, msg, 30.0)?,
            &["task", "run", "values", "text"],
        ))
    }

    fn answer_ask(&self, a: &Value) -> R<Value> {
        let place = self.where_(text(&a["host"]))?;
        let values = if truthy(&a["values"]) {
            a["values"].clone()
        } else {
            json!({})
        };
        self.request(&place, json!({"op": "inbox_press", "ask": field(a, "ask")?, "button": field(a, "button")?, "values": values, "as": self.me()}), 30.0)?;
        Ok(json!({"ask": a["ask"]}))
    }

    fn revise_ask(&self, a: &Value) -> R<Value> {
        let mut msg = json!({"op": "inbox_revise", "ask": field(a, "ask")?});
        for k in ["title", "body", "buttons", "form"] {
            if let Some(v) = a.get(k) {
                msg[k] = v.clone();
            }
        }
        let got = self.request(&self.local, msg, 30.0)?;
        Ok(json!({"ask": field(&got, "ask")?, "version": field(&got, "version")?}))
    }

    fn chats(&self, a: &Value) -> R<Value> {
        let mut out = Vec::new();
        for s in self.sessions(&self.where_(text(&a["host"]))?)? {
            let bot = s.bot.clone().flatten().map(|b| b.name);
            if bot.is_none() && (truthy(&a["bots"]) || s.draft == Some(true)) {
                continue;
            }
            out.push(json!({"id": s.id, "title": s.title.clone().flatten(), "state": s.state,
                "bot": bot, "cwd": s.cwd.clone().flatten(), "model": s.model.clone().flatten()}));
        }
        let me = self.me();
        out.sort_by_key(|s| me.is_none_or(|m| s["id"] != m));
        out.truncate(200);
        Ok(Value::Array(out))
    }

    fn read_chat(&self, a: &Value) -> R<Value> {
        let session = crate::text::str_of(&field(a, "session")?);
        let (place, _) = self.find(&session, text(&a["host"]), false)?;
        let offset = a["offset"]
            .as_i64()
            .filter(|o| *o >= 0 && !a["offset"].is_boolean());
        let mut said: Vec<(String, String)> = Vec::new();
        for (who, text, _) in self.records(&place, &session, offset)? {
            if text.trim().is_empty() {
                continue;
            }
            match said.last_mut() {
                Some(last) if last.0 == who => {
                    last.1.push('\n');
                    last.1.push_str(&text);
                }
                _ => said.push((who, text)),
            }
        }
        let n = (int_or(&a["last"], 6.0)? as i64).max(1) as usize;
        let shown: Vec<&(String, String)> = if offset.is_some() {
            said.iter().take(n).collect()
        } else {
            said.iter().skip(said.len().saturating_sub(n)).collect()
        };
        Ok(
            json!({"session": a["session"], "messages": shown.iter().map(|(w, t)| json!({"who": w, "text": cut(&[t])})).collect::<Vec<_>>()}),
        )
    }

    fn search_chats(&self, a: &Value) -> R<Value> {
        let query = text(&a["query"])
            .filter(|q| !q.trim().is_empty())
            .ok_or_else(|| Error::value("query: the text to look for"))?;
        let limit = (int_or(&a["limit"], SEARCH_LIMIT as f64)? as i64).clamp(1, SEARCH_MAX);
        let mut msg = json!({"op": "search_chats", "query": query, "regex": a["regex"] == true, "bots": a["bots"] == true, "limit": limit});
        if let Some(days) = a["days"]
            .as_f64()
            .filter(|d| *d > 0.0 && !a["days"].is_boolean())
        {
            msg["since"] = serde_json::Value::from(now() - days * 86400.0);
        }
        let hits: Arc<Mutex<Vec<Value>>> = Arc::default();
        let missed: Arc<Mutex<Vec<Value>>> = Arc::default();
        let threads: Vec<_> = self
            .places(text(&a["host"]))?
            .into_iter()
            .map(|(_, name, place)| {
                let (mesh, msg, hits, missed) =
                    (self.clone(), msg.clone(), hits.clone(), missed.clone());
                std::thread::spawn(move || match mesh.request(&place, msg, 120.0) {
                    Ok(got) => hits.lock().unwrap().extend(
                        got["hits"].as_array().into_iter().flatten().map(|h| {
                            let mut out = json!({"host": name});
                            for (k, v) in h.as_object().into_iter().flatten() {
                                out[k] = v.clone();
                            }
                            out
                        }),
                    ),
                    Err(e) => missed
                        .lock()
                        .unwrap()
                        .push(json!({"host": name, "error": e.text})),
                })
            })
            .collect();
        for t in threads {
            let _ = t.join();
        }
        let mut hits = hits.lock().unwrap().clone();
        hits.sort_by(|x, y| {
            epoch(&y["at"])
                .partial_cmp(&epoch(&x["at"]))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(limit as usize);
        let mut out = json!({"hits": hits});
        let missed = missed.lock().unwrap().clone();
        if !missed.is_empty() {
            out["missed"] = json!(missed);
        }
        Ok(out)
    }

    /// A chat's messages, in order: [(who, text, tool)], from offset to its end, else from its last 2 MiB.
    fn records(
        &self,
        place: &Where,
        session: &str,
        offset: Option<i64>,
    ) -> R<Vec<(String, String, bool)>> {
        let first = self.request(
            place,
            json!({"op": "transcript", "session": session, "offset": 0, "limit": 1}),
            30.0,
        )?;
        let size = field(&first, "size")?.as_i64().unwrap_or(0);
        let mut at = match offset {
            None => (size - (2 << 20)).max(0),
            Some(o) => o.min(size),
        };
        let mut data = Vec::new();
        loop {
            let got = self.request(
                place,
                json!({"op": "transcript", "session": session, "offset": at, "limit": 4 << 20}),
                30.0,
            )?;
            data.extend(
                STANDARD
                    .decode(got["data"].as_str().unwrap_or_default())
                    .unwrap_or_default(),
            );
            let next = got["next"].as_i64().unwrap_or(at);
            if next <= at || next >= got["size"].as_i64().unwrap_or(0) || data.len() > 64 << 20 {
                break;
            }
            at = next;
        }
        let text = String::from_utf8_lossy(&data);
        Ok(crate::text::splitlines(&text)
            .into_iter()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|rec| said_of(&rec).map(|(w, t, tool, _)| (w, t, tool)))
            .collect())
    }

    /// How far a chat's got with what it was asked.
    fn chat(&self, place: &Where, session: &str, text: Option<&str>, offset: u64) -> Chat {
        let records = self
            .records(place, session, Some(offset as i64))
            .unwrap_or_default();
        let mut at = None;
        for (i, (who, said, tool)) in records.iter().enumerate() {
            if who == "user"
                && !tool
                && !said.trim().is_empty()
                && text.is_none_or(|t| str::trim(unsaid(said)) == str::trim(t))
            {
                at = Some(i);
                if text.is_some() {
                    break;
                }
            }
        }
        let Some(at) = at else { return Chat::default() };
        let (mut said, mut last, mut after) = (Vec::new(), Vec::new(), false);
        for (who, words, tool) in &records[at + 1..] {
            if who == "user" && !tool && !words.trim().is_empty() {
                after = true;
                break;
            }
            if who == "assistant" {
                if !words.trim().is_empty() {
                    said.push(words.clone());
                }
                if *tool {
                    last.clear();
                } else if !words.trim().is_empty() {
                    last.push(words.clone());
                }
            }
        }
        Chat {
            asked: true,
            answer: last.join("\n"),
            said: said.join("\n"),
            next: after,
        }
    }

    fn message_chat(&self, a: &Value) -> R<Value> {
        let session = crate::text::str_of(&field(a, "session")?);
        if Some(session.as_str()) == self.me() {
            return Err(Error::value("that's this chat"));
        }
        let (place, s) = self.find(&session, text(&a["host"]), true)?;
        if Some(s.id.as_str()) == self.me() {
            return Err(Error::value("that's this chat"));
        }
        let named = self.named(&place);
        let title = json!(chat_name(&s));
        let wait = a.get("wait").is_none_or(truthy);
        let timeout = if truthy(&a["timeout_s"]) {
            int_or(&a["timeout_s"], WAIT_S)?
        } else {
            WAIT_S
        };
        let got = self.ask(
            &place,
            &s.id,
            &crate::text::str_of(&field(a, "text")?),
            wait,
            timeout,
            title,
            a["notify"] != false,
        )?;
        Ok(merged(got, &named))
    }

    pub fn call(&self, name: &str, a: &Value) -> R<Value> {
        match name {
            "hosts" => self.hosts(),
            "subscriptions" => self.subscriptions(a),
            "start_session" => self.start_session(a),
            "chats" => self.chats(a),
            "bot_docs" => self.bot_docs(a),
            "read_chat" => self.read_chat(a),
            "search_chats" => self.search_chats(a),
            "message_chat" => self.message_chat(a),
            "tasks" => self.tasks(a),
            "task" => self.task(a),
            "set_task" => self.set_task(a),
            "run_task" => self.run_task(a, None),
            "inline_task" => {
                let once = pick(a, &["script", "runtime", "name", "timeout_s", "stop_on"]);
                let once = Value::Object(
                    once.as_object()
                        .unwrap()
                        .iter()
                        .filter(|(_, v)| !v.is_null())
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                );
                self.run_task(a, Some(once))
            }
            "task_sdk" => self.task_sdk(a),
            "task_run" => {
                let (place, sid) = self.bot_at(a)?;
                self.task_run_of(&place, &sid, &field(a, "run")?, true)
            }
            "answer_task" => self.answer_task(a),
            "answer_ask" => self.answer_ask(a),
            "revise_ask" => self.revise_ask(a),
            "call_op" => self.call_op(a),
            _ => Err(Error::value(format!("unknown mesh tool {name:?}"))),
        }
    }
}

#[derive(Default)]
struct Chat {
    asked: bool,
    answer: String,
    said: String,
    next: bool,
}

/// _answer's keyword arguments.
struct Answer {
    skip: i64,
    req: Option<Value>,
    text: Option<String>,
    kind: &'static str,
    offset: u64,
    end: Option<Instant>,
    title: Value,
    notify: bool,
    asks: bool,
    skip_first: Option<i64>,
    kept: bool,
}

impl Default for Answer {
    fn default() -> Self {
        Answer {
            skip: 0,
            req: None,
            text: None,
            kind: "subagent",
            offset: 0,
            end: None,
            title: Value::Null,
            notify: false,
            asks: false,
            skip_first: None,
            kept: false,
        }
    }
}

fn cut_owned(parts: &[String]) -> String {
    cut(&parts.iter().map(String::as_str).collect::<Vec<_>>())
}

fn or_empty(v: &Value) -> String {
    if truthy(v) {
        crate::text::str_of(v)
    } else {
        String::new()
    }
}

/// {k: d[k]} for the keys of keys d has.
fn pick(d: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|k| d.get(*k).map(|v| ((*k).to_owned(), v.clone())))
            .collect(),
    )
}

/// {**got, **named}.
fn merged(got: Value, named: &Value) -> Value {
    let mut out = got;
    for (k, v) in named.as_object().into_iter().flatten() {
        out[k] = v.clone();
    }
    out
}

/// A host's subscriptions (its hello's info; got: its accounts list's answer), each with the models it runs.
fn subscriptions_of(info: &Value, got: &Value) -> R<Value> {
    if truthy(&got["error"]) {
        return Err(Error::value(crate::text::str_of(&got["error"])));
    }
    let providers = ["claude", "codex", "antigravity"];
    let other: Vec<Value> = info["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["models"].as_array().cloned().unwrap_or_default())
        .map(|m| m["value"].clone())
        .collect();
    let mut runs: Map<String, Value> = providers
        .iter()
        .map(|p| ((*p).to_owned(), json!([])))
        .collect();
    for m in info["models"].as_array().into_iter().flatten() {
        if let Some(v) = m["value"].as_str()
            && !other.contains(&m["value"])
            && !v.starts_with("agent/")
        {
            let p = if v.starts_with("codex/") {
                "codex"
            } else if v.starts_with("antigravity/") {
                "antigravity"
            } else {
                "claude"
            };
            runs[p].as_array_mut().unwrap().push(json!(v));
        }
    }
    let defaults = if truthy(&got["defaults"]) {
        got["defaults"].clone()
    } else {
        json!({})
    };
    let off: Vec<Value> = got["disabled"].as_array().cloned().unwrap_or_default();
    let missing = if truthy(&got["missing"]) {
        got["missing"].clone()
    } else {
        json!({})
    };
    let has = |p: &str| match p {
        "claude" => {
            truthy(&got["claude_cli"]) || runs["claude"].as_array().is_some_and(|r| !r.is_empty())
        }
        "codex" => missing.get("codex").is_none(),
        _ => missing.get("antigravity").is_none() && truthy(&got["antigravity_cli"]),
    };
    let cli_name = crate::wording::say("subscriptions.cli_default", &[]);
    let mut all: Vec<Value> = providers
        .iter()
        .filter(|p| has(p))
        .map(|p| json!({"id": "", "provider": p, "name": cli_name, "kind": "cli"}))
        .collect();
    all.extend(
        got["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| {
                a["provider"]
                    .as_str()
                    .is_some_and(|p| providers.contains(&p))
            })
            .cloned(),
    );
    let last = if truthy(&got["last_usage"]) {
        got["last_usage"].clone()
    } else {
        json!({})
    };
    Ok(Value::Array(
        all.iter()
            .map(|a| {
                let provider = a["provider"].as_str().unwrap_or_default();
                let id = a["id"].as_str().unwrap_or_default();
                let usage_key = if !id.is_empty() {
                    id
                } else if provider == "claude" {
                    ""
                } else {
                    provider
                };
                let read = last.get(usage_key).cloned().unwrap_or(json!({}));
                let read = if truthy(&read) { read } else { json!({}) };
                let usage: Vec<Value> = read["usage"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|u| u.is_object() && u.get("percent").is_some_and(|p| !p.is_null()))
                    .map(|u| {
                        let window = if truthy(&u["key"]) {
                            u["key"].clone()
                        } else {
                            u.get("name").cloned().unwrap_or(Value::Null)
                        };
                        let mut out = json!({"window": window, "percent": u["percent"]});
                        if u.get("resets").is_some_and(|r| !r.is_null()) {
                            out["resets"] = u["resets"].clone();
                        }
                        out["read"] = read.get("read").cloned().unwrap_or(Value::Null);
                        out
                    })
                    .collect();
                let off_key = if !id.is_empty() {
                    id
                } else if provider == "codex" {
                    "codex"
                } else if provider == "antigravity" {
                    "antigravity"
                } else {
                    ""
                };
                let models = runs
                    .get(provider)
                    .filter(|r| truthy(r))
                    .cloned()
                    .unwrap_or(json!([]));
                let mut out = Map::new();
                for k in ["id", "provider", "name", "kind"] {
                    out.insert(k.into(), a.get(k).cloned().unwrap_or(Value::Null));
                }
                out.insert(
                    "default".into(),
                    json!(defaults.get(provider).cloned().unwrap_or(json!("")) == a["id"]),
                );
                out.insert("disabled".into(), json!(off.contains(&json!(off_key))));
                out.insert("models".into(), models);
                out.insert("usage".into(), json!(usage));
                Value::Object(out)
            })
            .collect(),
    ))
}

/// A tool's answer as MCP content: its JSON (indent 1, as Python writes it), or its text, then its pictures.
pub(crate) fn content(got: Value) -> Value {
    let mut got = got;
    let images = got.as_object_mut().and_then(|m| m.shift_remove(IMAGES));
    let text = match &got {
        Value::String(s) => s.clone(),
        other => crate::text::json_pretty(other),
    };
    let mut content = vec![json!({"type": "text", "text": text})];
    for p in images
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mime = if truthy(&p["mime"]) {
            crate::text::str_of(&p["mime"])
        } else {
            "image/png".into()
        };
        content.push(mcp::image(&p["data"], &mime));
    }
    json!({"content": content})
}

/// An MCP server of tools, each called as call(name, args), its answer given as JSON or text (serve_tools).
pub(crate) fn serve_tools(
    name: &'static str,
    list: Value,
    call: impl Fn(&str, &Value) -> R<Value> + Send + Sync + 'static,
) {
    let names: Vec<String> = list
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect();
    let title = match name {
        "chat" => "Chat",
        "mesh" => "Mesh",
        "emission" => "Emission",
        "multiplex" => "Multiplex",
        other => other,
    };
    mcp::serve(
        name,
        title,
        list,
        Arc::new(move |tool: &str, args: Value, cancel: Cancel| {
            CALL.with(|c| *c.borrow_mut() = Some(cancel));
            if !names.iter().any(|n| n == tool) {
                return Err(Error::value(format!("no tool {tool}")));
            }
            Ok(Some(content(call(tool, &args)?)))
        }),
    );
}

pub(crate) fn serve(
    me: Option<String>,
    socket: Option<PathBuf>,
    meta: bool,
    only: Option<Vec<String>>,
) {
    let mesh = Mesh::new(me, socket, meta, None);
    serve_tools(
        NAME,
        mcp::listed(TOOLS, only.as_deref()),
        move |name, args| mesh.call(name, args),
    );
}

/// What a mesh tool says about waiting to be told, which an agent outside the apps (no chat of its own) can't be.
const NOTIFIED: &str = " With wait false, its answer comes to you as a message from it once its turn ends (or what \
                        stopped it, or the permission it waits on).";

/// The mesh's tools and Record's notebooks for an agent outside the apps (`baude-daemon mcp`, baude-mcp): by is who
/// it is, to the chats it messages and on the edits it proposes.
pub(crate) fn serve_outside(socket: Option<PathBuf>, by: String) {
    let mut tools: Vec<Value> = serde_json::from_str(TOOLS).expect("mesh tools list");
    for t in &mut tools {
        if let Some(d) = t["description"].as_str() {
            t["description"] = json!(d.replace(NOTIFIED, ""));
        }
        if let Some(props) = t["inputSchema"]["properties"].as_object_mut() {
            props.remove("notify");
        }
    }
    let notebooks: Vec<Value> =
        serde_json::from_str(super::lists::NOTEBOOKS).expect("notebook tools list");
    let notebook_names: Vec<String> = notebooks
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect();
    tools.extend(notebooks);
    let mesh = Mesh::new(None, socket, false, Some(by.clone()));
    serve_tools("baude", Value::Array(tools), move |name, args| {
        if notebook_names.iter().any(|n| n == name) {
            super::notebooks::call(&mesh, &by, name, args)
        } else {
            mesh.call(name, args)
        }
    });
}
