//! This machine's inference providers (Apple's, MLX's, Ollama's, an OpenAI-compatible endpoint's), as Python's
//! baudelib/providers.py finds them.

use std::path::Path;

use serde_json::Value;

use crate::server::{Host, Sender};

/// Whether the host's Antigravity CLI default is signed in (a probe started in the background when stale).
pub(crate) fn antigravity_cli_signed_in(_host: &Host) -> bool {
    crate::antigravity::cli_signed_in()
}

/// Whether the first look at the Antigravity CLI's sign-in hasn't answered yet.
pub(crate) fn antigravity_cli_pending(_host: &Host) -> bool {
    crate::antigravity::cli_pending()
}

/// An Antigravity account signed in: its models looked for now.
pub(crate) fn antigravity_signed_in(host: &Host, profile: &str) {
    crate::antigravity::signed_in(&mut host.lock().unwrap(), profile);
}

/// Whether agy, run with an isolated Gemini folder, is signed in there.
pub(crate) fn antigravity_probe_home(home: &Path) -> bool {
    crate::antigravity::exe().is_some_and(|exe| {
        crate::antigravity::probe(
            &exe,
            "",
            Some(&home.to_string_lossy()),
            std::time::Duration::from_secs(45),
        )
        .0
    })
}

/// agy's sign-in for an account (antigravity.launch_spec's login): accounts.rs's.
pub(crate) fn antigravity_sign_in(
    host: &Host,
    conn: u64,
    msg: &Value,
    tx: &Sender,
) -> Result<(), baude_accounts::Error> {
    crate::accounts::antigravity_sign_in(host, conn, msg, tx)
}

/// A Codex subscription's limits (its ChatGPT usage endpoint), None for an API-key sign-in; an expired login
/// refreshed by Codex's App Server first.
pub(crate) fn codex_usage(
    profile: &str,
) -> Result<Option<Vec<baude_accounts::Limit>>, baude_accounts::Error> {
    let exe = crate::codex::exe();
    match crate::codex::rate_limits(exe.as_deref(), profile, std::time::Duration::from_secs(20)) {
        Ok(Some(snapshot)) => {
            let limits = baude_accounts::codex_limits(&snapshot);
            Ok((!limits.is_empty()).then_some(limits))
        }
        Ok(None) => Ok(None),
        Err(crate::codex::LimitsError::SignedOut) => {
            Err(baude_accounts::Error::Say("subscriptions.codex_signed_out"))
        }
        Err(crate::codex::LimitsError::Failed(e)) => {
            Err(baude_accounts::Error::Os(std::io::Error::other(e)))
        }
    }
}

/// A running Antigravity app's quota pools, if its local server says them (else a disposable agy's).
pub(crate) fn antigravity_limits(profile: &str) -> Option<Vec<baude_accounts::Limit>> {
    let home = if profile.is_empty() {
        String::new()
    } else {
        baude_accounts::antigravity_home(profile).ok()?
    };
    crate::antigravityquota::read(&home, true)
}

// ---- this machine's providers (providers.py's found, look, usable, local_providers)

use std::{
    io::Read,
    sync::{Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde_json::{Map, json};

use crate::{models, wording::say};

pub(crate) const OLLAMA_PORT: u16 = 11434;
const MAX_AGE: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(2);
const WAIT: Duration = Duration::from_secs(4);
pub(crate) const DEFAULT_WINDOW: i64 = 32768;
const OLLAMA_WINDOW: i64 = 4096;
const NO_PI: &str = "pi isn't installed";
/// deps' ollama probe's answer for an Ollama that answered wanting a key (deps.running_key).
pub(crate) const WANTS_KEY: i64 = -401;

fn re(pattern: &'static str) -> regex::Regex {
    regex::Regex::new(pattern).unwrap()
}

fn settings() -> Value {
    crate::state::read_json(&models::settings_path())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// settings.json's endpoints, those with an id and a url: [{"id", "name", "url", "key", "window"}].
pub(crate) fn endpoints(st: &Value) -> Vec<Value> {
    let id_re = re(r"^[a-z0-9][a-z0-9_-]{0,30}$");
    st["endpoints"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| {
            e["id"].as_str().is_some_and(|i| id_re.is_match(i))
                && e["url"].as_str().is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"))
        })
        .map(|e| {
            let name = if models::truthy(&e["name"]) { baude_wire::py::py_str(&e["name"]) } else { e["id"].as_str().unwrap().to_owned() };
            json!({"id": e["id"], "name": name, "url": e["url"].as_str().unwrap().trim_end_matches('/'),
                   "key": if e["key"].is_string() { e["key"].clone() } else { Value::Null },
                   "window": if e["window"].as_i64().is_some_and(|w| w > 0) && !e["window"].is_boolean() { e["window"].clone() } else { Value::Null }})
        })
        .collect()
}

/// An endpoint's key: "$NAME" or "${NAME}", that environment variable's; else as written; None for none.
pub(crate) fn key_of(ep: &Value) -> Option<String> {
    let k = ep["key"].as_str().filter(|k| !k.is_empty())?;
    match re(r"^\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?$").captures(k) {
        Some(c) => std::env::var(&c[1]).ok(),
        None => Some(k.to_owned()),
    }
}

/// The key an endpoint of this machine's needs (local_providers' id: openai/<id>).
pub(crate) fn endpoint_key(pid: &str) -> Option<String> {
    let eid = pid.strip_prefix("openai/")?;
    endpoints(&settings())
        .iter()
        .find(|e| e["id"] == eid)
        .and_then(key_of)
}

/// Where Ollama is: settings.json's ollama_url, else OLLAMA_HOST, else 127.0.0.1:11434, read as Ollama reads it.
pub(crate) fn ollama_url(st: &Value) -> String {
    let raw = st["ollama_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| std::env::var("OLLAMA_HOST").ok().filter(|s| !s.is_empty()))
        .unwrap_or_default();
    let raw = raw.trim().trim_end_matches('/').to_owned();
    if raw.is_empty() {
        return format!("http://127.0.0.1:{OLLAMA_PORT}");
    }
    let schemed = raw.contains("://");
    let full = if schemed {
        raw.clone()
    } else {
        format!("http://{raw}")
    };
    let Ok(u) = url::Url::parse(&full) else {
        return format!("http://127.0.0.1:{OLLAMA_PORT}");
    };
    let mut host = u
        .host_str()
        .unwrap_or("127.0.0.1")
        .trim_matches(['[', ']'])
        .to_owned();
    if host.is_empty() {
        host = "127.0.0.1".into();
    }
    if host == "0.0.0.0" || host == "::" {
        host = "127.0.0.1".into();
    }
    let port = u.port().unwrap_or(if !schemed {
        OLLAMA_PORT
    } else if u.scheme() == "https" {
        443
    } else {
        80
    });
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    format!(
        "{}://{host}:{port}{}",
        u.scheme(),
        u.path().trim_end_matches('/')
    )
}

fn local_url(url: &str) -> bool {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_owned()))
        .unwrap_or_default();
    matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") || host.ends_with(".localhost")
}

/// A fetch's failure: Os (Python's OSError, as it reads) or Value (its answer isn't JSON).
#[derive(Debug)]
pub(crate) enum Fetch {
    Os(String),
    Value,
}

/// Why a request didn't get through, as Python's urllib says it (its URLError's reason).
pub(crate) fn reason(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "timed out".into(),
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => "timed out".into(),
        ureq::Error::Io(io) => crate::state::os_text(io, None),
        ureq::Error::ConnectionFailed => {
            #[cfg(unix)]
            let err = std::io::Error::from_raw_os_error(libc::ECONNREFUSED);
            #[cfg(not(unix))]
            let err = std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                "Connection refused",
            );
            crate::state::os_text(&err, None)
        }
        other => other.to_string(),
    }
}

pub(crate) fn agent(timeout: Duration, url: &str) -> ureq::Agent {
    let mut b = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false);
    if local_url(url) {
        b = b.proxy(None);
    }
    b.build().new_agent()
}

/// A server's JSON answer to url (body: JSON POSTed; method: another verb).
pub(crate) fn fetch(
    url: &str,
    body: Option<&Value>,
    timeout: Duration,
    key: Option<&str>,
    method: Option<&str>,
) -> Result<Value, Fetch> {
    let agent = agent(timeout, url);
    let method = method.unwrap_or(if body.is_some() { "POST" } else { "GET" });
    let mut req = ureq::http::Request::builder()
        .method(method)
        .uri(url)
        .header("Content-Type", "application/json");
    if let Some(key) = key {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let data = body
        .map(|b| serde_json::to_vec(b).unwrap())
        .unwrap_or_default();
    let req = req.body(data).map_err(|e| Fetch::Os(e.to_string()))?;
    let mut resp = agent.run(req).map_err(|e| Fetch::Os(reason(&e)))?;
    let status = resp.status();
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .map_err(|e| Fetch::Os(reason(&e)))?;
    if status.as_u16() >= 400 {
        let said = serde_json::from_slice::<Value>(if bytes.is_empty() { b"{}" } else { &bytes })
            .ok()
            .map(|v| v["error"].clone())
            .unwrap_or(Value::Null);
        let said = if said.is_object() {
            said["message"].clone()
        } else {
            said
        };
        let said = if models::truthy(&said) {
            baude_wire::py::py_str(&said)
        } else {
            status.canonical_reason().unwrap_or("").to_owned()
        };
        return Err(Fetch::Os(format!("{}: {said}", status.as_u16())));
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(|_| Fetch::Value)
}

fn unreachable(url: &str, e: &Fetch) -> String {
    let text = match e {
        Fetch::Os(t) => t.clone(),
        Fetch::Value => "Expecting value: line 1 column 1 (char 0)".into(),
    };
    let low = text.to_lowercase();
    if low.contains("refused") {
        say("model_providers.not_running", &[("url", json!(url))])
    } else if low.contains("timed out") {
        say("model_providers.not_answering", &[("url", json!(url))])
    } else {
        say(
            "model_providers.said",
            &[("url", json!(url)), ("why", json!(text))],
        )
    }
}

// ---- Ollama

static SHOWN: Mutex<Option<std::collections::HashMap<String, Value>>> = Mutex::new(None);

/// Ollama's /api/show for a model (kept by digest), {} if it didn't say.
pub(crate) fn ollama_show(url: &str, name: &str, digest: Option<&str>, timeout: Duration) -> Value {
    if let Some(d) = digest
        && let Some(v) = SHOWN.lock().unwrap().as_ref().and_then(|m| m.get(d))
    {
        return v.clone();
    }
    let Ok(shown) = fetch(
        &format!("{url}/api/show"),
        Some(&json!({"model": name})),
        timeout,
        None,
        None,
    ) else {
        return json!({});
    };
    let shown = if models::truthy(&shown) {
        shown
    } else {
        json!({})
    };
    if let Some(d) = digest {
        SHOWN
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .insert(d.to_owned(), shown.clone());
    }
    shown
}

fn ollama_loaded(url: &str, timeout: Duration) -> Map<String, Value> {
    let Ok(ps) = fetch(&format!("{url}/api/ps"), None, timeout, None, None) else {
        return Map::new();
    };
    ps["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m.is_object())
        .map(|m| {
            let name = if models::truthy(&m["name"]) {
                &m["name"]
            } else {
                &m["model"]
            };
            (baude_wire::py::py_str(name), m["context_length"].clone())
        })
        .collect()
}

fn int(v: &Value) -> Option<i64> {
    (!v.is_boolean()).then(|| v.as_i64()).flatten()
}

fn ollama_window(shown: &Value, loaded: &Value) -> i64 {
    let trained = shown["model_info"].as_object().and_then(|i| {
        i.iter()
            .find(|(k, v)| k.ends_with(".context_length") && int(v).is_some())
            .and_then(|(_, v)| int(v))
    });
    if let Some(l) = int(loaded).filter(|l| *l > 0) {
        return l;
    }
    let num_ctx = re(r"(?m)^num_ctx\s+(\d+)")
        .captures(shown["parameters"].as_str().unwrap_or(""))
        .and_then(|c| c[1].parse::<i64>().ok());
    let env = std::env::var("OLLAMA_CONTEXT_LENGTH")
        .ok()
        .and_then(|e| e.parse::<i64>().ok())
        .filter(|e| *e > 0);
    let window = num_ctx.or(env).unwrap_or(OLLAMA_WINDOW);
    trained
        .filter(|t| *t != 0)
        .map_or(window, |t| window.min(t))
}

fn ollama_entry(name: &str, shown: &Value, loaded: &Value, size: &Value) -> Option<Value> {
    let caps: Vec<&str> = shown["capabilities"]
        .as_array()
        .filter(|c| !c.is_empty())
        .map_or_else(
            || vec!["completion"],
            |c| c.iter().filter_map(Value::as_str).collect(),
        );
    if !caps.contains(&"completion") {
        return None;
    }
    let mut entry = json!({"value": format!("ollama/{name}"), "resolvedModel": name, "displayName": name,
        "provider": "ollama", "providerName": "Ollama", "tools": caps.contains(&"tools"),
        "input": if caps.contains(&"vision") { json!(["text", "image"]) } else { json!(["text"]) },
        "window": ollama_window(shown, loaded)});
    if caps.contains(&"thinking") {
        entry["thinking"] = json!(true);
        entry.as_object_mut().unwrap().extend(models::effort());
    }
    if models::truthy(size) {
        entry["size"] = size.clone();
    }
    Some(entry)
}

fn ollama(st: &Value, timeout: Duration) -> Value {
    let url = ollama_url(st);
    let mut out = json!({"id": "ollama", "name": "Ollama", "url": url, "version": null, "models": [], "error": null});
    let tags = fetch(&format!("{url}/api/version"), None, timeout, None, None)
        .map(|v| {
            out["version"] = if v.is_null() {
                Value::Null
            } else {
                v["version"].clone()
            }
        })
        .and_then(|()| fetch(&format!("{url}/api/tags"), None, timeout, None, None));
    let tags = match tags {
        Ok(t) => t,
        Err(e) => {
            out["error"] = json!(unreachable(&url, &e));
            return out;
        }
    };
    let loaded = ollama_loaded(&url, timeout);
    for m in tags["models"].as_array().into_iter().flatten() {
        let name = if models::truthy(&m["name"]) {
            &m["name"]
        } else {
            &m["model"]
        };
        let Some(name) = name.as_str().filter(|n| !n.is_empty()) else {
            continue;
        };
        let shown = ollama_show(&url, name, m["digest"].as_str(), timeout);
        let Some(mut entry) = ollama_entry(
            name,
            &shown,
            loaded.get(name).unwrap_or(&Value::Null),
            &m["size"],
        ) else {
            continue;
        };
        if m["digest"].is_string() {
            entry["digest"] = m["digest"].clone();
        }
        out["models"].as_array_mut().unwrap().push(entry);
    }
    out
}

// ---- OpenAI-compatible servers

fn endpoint_window(listed: &Value, ep: &Value, props: &Value) -> i64 {
    if let Some(w) = int(&ep["window"]).filter(|w| *w != 0) {
        return w;
    }
    for k in [
        "loaded_context_length",
        "max_model_len",
        "context_length",
        "context_window",
        "max_context_length",
    ] {
        if let Some(n) = int(&listed[k]).filter(|n| *n > 0) {
            return n;
        }
    }
    int(&props["default_generation_settings"]["n_ctx"])
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_WINDOW)
}

fn endpoint(ep: &Value, timeout: Duration) -> Value {
    let pid = format!("openai/{}", ep["id"].as_str().unwrap_or(""));
    let url = ep["url"].as_str().unwrap_or("");
    let mut out = json!({"id": pid, "name": ep["name"], "url": url, "models": [], "error": null});
    let listed = match fetch(
        &format!("{url}/models"),
        None,
        timeout,
        key_of(ep).as_deref(),
        None,
    ) {
        Ok(l) => {
            if models::truthy(&l) {
                l
            } else {
                json!({})
            }
        }
        Err(e) => {
            out["error"] = json!(unreachable(url, &e));
            return out;
        }
    };
    if !listed["data"].is_array() {
        out["error"] = json!(say("model_providers.not_openai", &[("url", json!(url))]));
        return out;
    }
    let props = if url.ends_with("/v1") && !models::truthy(&ep["window"]) {
        fetch(
            &format!("{}/props", &url[..url.len() - 3]),
            None,
            timeout,
            None,
            None,
        )
        .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let embed = regex::RegexBuilder::new("embed|rerank|whisper|tts")
        .case_insensitive(true)
        .build()
        .unwrap();
    for m in listed["data"].as_array().unwrap() {
        let Some(mid) = m["id"]
            .as_str()
            .filter(|i| !i.is_empty() && !embed.is_match(i))
        else {
            continue;
        };
        out["models"].as_array_mut().unwrap().push(
            json!({"value": format!("openai/{}/{mid}", ep["id"].as_str().unwrap_or("")),
            "resolvedModel": mid, "displayName": mid, "provider": pid, "providerName": ep["name"],
            "tools": true, "input": ["text"], "window": endpoint_window(m, ep, &props)}),
        );
    }
    out
}

// ---- found

/// The providers found on disk, at once: Apple's (macOS) and MLX's.
fn look_here() -> Vec<Value> {
    let mut out = Vec::new();
    if cfg!(target_os = "macos") {
        let mut apple = models::apple_model();
        apple["provider"] = json!("apple");
        apple["providerName"] = json!("Apple");
        out.push(json!({"id": "apple", "name": "Apple", "models": [apple],
            "error": if models::apple_exe().is_some() { Value::Null } else { json!(say("model_providers.apple_not_built", &[])) }}));
    }
    let missing = models::mlx_missing();
    let mlx: Vec<Value> = models::downloaded_models()
        .into_iter()
        .map(|mut m| {
            m["provider"] = json!("mlx");
            m["providerName"] = json!("MLX");
            m
        })
        .collect();
    out.push(json!({"id": "mlx", "name": "MLX", "models": mlx,
        "error": if missing.is_empty() { Value::Null } else { json!(missing.join("; ")) }, "needs": missing}));
    out
}

/// This machine's providers, looked for now, in ORDER, the endpoints last.
fn look() -> Vec<Value> {
    let st = settings();
    let pi = models::pi_installed();
    let mut out = look_here();
    let eps = endpoints(&st);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut keys = vec!["ollama".to_owned()];
    {
        let (tx, st) = (tx.clone(), st.clone());
        std::thread::spawn(move || {
            let _ = tx.send(("ollama".to_owned(), ollama(&st, TIMEOUT)));
        });
    }
    for e in &eps {
        let (tx, e) = (tx.clone(), e.clone());
        let id = e["id"].as_str().unwrap().to_owned();
        keys.push(id.clone());
        std::thread::spawn(move || {
            let _ = tx.send((id, endpoint(&e, TIMEOUT)));
        });
    }
    drop(tx);
    let deadline = Instant::now() + TIMEOUT * 3 + Duration::from_secs(1);
    let mut found = std::collections::HashMap::new();
    while found.len() < keys.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok((k, p)) => {
                found.insert(k, p);
            }
            Err(_) => break,
        }
    }
    for k in keys {
        let Some(mut p) = found.remove(&k) else {
            continue;
        };
        if p["error"].is_null() && !pi && p["models"].as_array().is_some_and(|m| !m.is_empty()) {
            p["error"] = json!(NO_PI);
        }
        out.push(p);
    }
    out
}

#[derive(Default)]
struct State {
    at: Option<Instant>,
    providers: Option<Vec<Value>>,
    looking: bool,
    started: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State {
    at: None,
    providers: None,
    looking: false,
    started: None,
});
static LOOKED: Condvar = Condvar::new();
static CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// What to call when what's found changes (the host's info, said again).
pub(crate) fn on_change(f: impl Fn() + Send + Sync + 'static) {
    let _ = CHANGED.set(Box::new(f));
}

fn shape(ps: &Option<Vec<Value>>) -> Vec<Value> {
    ps.iter()
        .flatten()
        .map(|p| {
            json!([
                p["id"],
                p["error"],
                p["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|m| json!([m["value"], m.get("tools"), m.get("digest")]))
                    .collect::<Vec<_>>()
            ])
        })
        .collect()
}

fn publish(now: Vec<Value>) {
    let changed = {
        let mut st = STATE.lock().unwrap();
        let was = st.providers.replace(now);
        shape(&was) != shape(&st.providers)
    };
    LOOKED.notify_all();
    if changed && let Some(f) = CHANGED.get() {
        f();
    }
}

/// What's on disk (look_here) published now if nothing has been yet: what can_run and the model lists read under
/// the server's lock right after the host starts (its start: off the lock). The rest of the look on its thread.
pub(crate) fn first_look() {
    if STATE.lock().unwrap().providers.is_none() {
        publish(look_here());
    }
    runnable();
}

fn look_thread() {
    if STATE.lock().unwrap().providers.is_none() {
        publish(look_here());
    }
    let now = std::panic::catch_unwind(look).ok();
    if let Some(now) = now {
        publish(now);
    }
    let mut st = STATE.lock().unwrap();
    st.at = Some(Instant::now());
    st.looking = false;
    drop(st);
    LOOKED.notify_all();
}

/// This machine's providers as last found, looked for again on a thread once they're max_age old (zero: now).
/// wait: for what's found, at most WAIT from when the look began (the whole look, asked to be now).
pub(crate) fn found(wait: bool, max_age: Duration) -> Vec<Value> {
    let mut st = STATE.lock().unwrap();
    let stale = st
        .at
        .is_none_or(|at| max_age.is_zero() || at.elapsed() >= max_age);
    if stale && !st.looking {
        st.looking = true;
        st.started = Some(Instant::now());
        std::thread::Builder::new()
            .name("providers".into())
            .spawn(look_thread)
            .ok();
    }
    if wait && st.looking {
        let until = st.started.unwrap() + WAIT;
        while st.looking && (max_age.is_zero() || st.providers.is_none()) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            st = LOOKED.wait_timeout(st, left).unwrap().0;
        }
    }
    st.providers.clone().unwrap_or_default()
}

/// The providers that run models now: with models and no error (tools: only those models that call tools).
pub(crate) fn usable(providers: &[Value], tools: bool) -> Vec<Value> {
    providers
        .iter()
        .filter_map(|p| {
            let ms: Vec<Value> = p["models"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| !tools || m.get("tools").is_none_or(models::truthy))
                .cloned()
                .collect();
            (!ms.is_empty() && !models::truthy(&p["error"])).then(|| {
                let mut p = p.clone();
                p["models"] = json!(ms);
                p
            })
        })
        .collect()
}

/// The models besides Claude's this machine runs now (models.runnable_models), as last found.
/// Never waits, nor looks under the caller's lock: what the last look found (a look begun on a thread when it's
/// stale; the first one publishes what's on disk at once, and heads are told when it changes).
pub(crate) fn runnable() -> Vec<Value> {
    usable(&found(false, MAX_AGE), false)
        .into_iter()
        .flat_map(|p| p["models"].as_array().cloned().unwrap_or_default())
        .collect()
}

/// This machine's providers that run models now, as another host is told of them: [{"id", "kind", "name",
/// "base_url", "models"}]. Waits for a look (blocking: off the server's lock).
pub(crate) fn local_providers() -> Vec<Value> {
    let found_now: Vec<Value> = found(true, MAX_AGE)
        .into_iter()
        .map(|mut p| {
            if p["error"] == NO_PI {
                p["error"] = Value::Null;
            }
            p
        })
        .collect();
    usable(&found_now, false).into_iter().map(|p| {
        let id = p["id"].as_str().unwrap_or("").to_owned();
        let kind = if id.starts_with("openai/") { "openai".to_owned() } else { id.clone() };
        let base = match kind.as_str() {
            "ollama" => json!(format!("{}/v1", baude_wire::py::py_str(&p["url"]))),
            "openai" => p["url"].clone(),
            "mlx" => json!(crate::mlxserver::base_url()),
            _ => Value::Null,
        };
        let ms: Vec<Value> = p["models"].as_array().into_iter().flatten().map(|m| {
            let mut out = json!({"value": m["value"], "displayName": m["displayName"],
                "id": if models::truthy(&m["resolvedModel"]) { &m["resolvedModel"] } else { &m["value"] },
                "tools": m.get("tools").cloned().unwrap_or(json!(true)),
                "input": if models::truthy(&m["input"]) { m["input"].clone() } else { json!(["text"]) },
                "window": if models::truthy(&m["window"]) { m["window"].clone() } else if kind == "mlx" { json!(models::MLX_WINDOW) } else { Value::Null },
                "thinking": models::truthy(&m["thinking"]) || models::truthy(&m["supportsEffort"])});
            for k in ["version", "digest"] {
                if m[k].is_string() {
                    out[k] = m[k].clone();
                }
            }
            out
        }).collect();
        json!({"id": id, "kind": kind, "name": p["name"], "base_url": base, "models": ms})
    }).collect()
}

/// A deps probe's count (ollama: its models while it answers; mlx: the MLX models downloaded here), None: not ready.
pub(crate) fn probe(name: &str) -> Option<i64> {
    match name {
        "ollama" => match fetch(
            &format!("{}/api/tags", ollama_url(&settings())),
            None,
            TIMEOUT,
            None,
            None,
        ) {
            Ok(tags) => Some(
                tags["models"]
                    .as_array()
                    .map_or(0, |m| m.iter().filter(|m| m.is_object()).count())
                    as i64,
            ),
            Err(Fetch::Os(e)) if e.starts_with("401") => Some(WANTS_KEY),
            Err(_) => None,
        },
        "mlx" => models::mlx_missing()
            .is_empty()
            .then(|| models::downloaded_models().len() as i64),
        _ => None,
    }
}

/// Every local model loaded on this machine now (localmodels.loaded's: MLX's first), each with its chats.
pub(crate) fn local_models(chats: &[Value]) -> Value {
    json!(crate::localmodels::loaded(chats))
}

/// A body read in chunks of at most `size` (a provider's answer, as it comes).
pub(crate) fn read_chunk(reader: &mut impl Read, size: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0; size];
    let n = reader.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}
