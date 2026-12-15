//! This machine's inference providers (Apple's, MLX's, Ollama's, an OpenAI-compatible endpoint's), as Python's
//! baudelib/providers.py finds them.

use std::path::Path;

use serde_json::Value;

use crate::server::Host;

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

/// A Codex subscription's limits (its ChatGPT usage endpoint), None for an API-key sign-in; an expired login
/// refreshed by Codex's App Server first.
pub(crate) fn codex_usage(
    profile: &str,
) -> Result<Option<Vec<baude_accounts::Limit>>, baude_accounts::Error> {
    let exe = crate::codex::exe();
    match crate::codex::read_limits(exe.as_deref(), profile, std::time::Duration::from_secs(20)) {
        Ok(Some(snapshot)) => {
            let limits = snapshot.limits();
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

use std::collections::BTreeMap;

use baude_wire::types as wire;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::given::Scalar;

use crate::{
    models::{self, ModelEntry},
    wording::{say, say_with},
};

/// An OpenAI-compatible endpoint configured in settings.json.
#[derive(Clone, Debug)]
pub(crate) struct EndpointConfig {
    pub id: String,
    pub name: String,
    pub url: String,
    pub key: Option<String>,
    pub window: Option<i64>,
}

/// One inference provider found on this machine (Apple, MLX, Ollama, or an endpoint).
#[derive(Clone, Debug, Default)]
pub(crate) struct FoundProvider {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub version: Option<String>,
    pub models: Vec<ModelEntry>,
    pub error: Option<String>,
}

pub(crate) const OLLAMA_PORT: u16 = 11434;
const MAX_AGE: Duration = Duration::from_secs(15);
pub(crate) const TIMEOUT: Duration = Duration::from_secs(2);
const WAIT: Duration = Duration::from_secs(4);
pub(crate) const DEFAULT_WINDOW: i64 = 32768;
const OLLAMA_WINDOW: i64 = 4096;
const NO_PI: &str = "pi isn't installed";
/// deps' ollama probe's answer for an Ollama that answered wanting a key (deps.running_key).
pub(crate) const WANTS_KEY: i64 = -401;

fn re(pattern: &'static str) -> regex::Regex {
    regex::Regex::new(pattern).unwrap()
}

fn settings() -> models::Settings {
    models::settings()
}

/// settings.json's endpoints, those with an id and a url.
pub(crate) fn endpoints(st: &models::Settings) -> Vec<EndpointConfig> {
    let id_re = re(r"^[a-z0-9][a-z0-9_-]{0,30}$");
    st.endpoints
        .iter()
        .filter_map(|e| {
            let id = e.id.as_deref().filter(|i| id_re.is_match(i))?;
            let url = e.url.as_deref().filter(|u| u.starts_with("http://") || u.starts_with("https://"))?;
            let name = e.name.as_ref().filter(|n| n.truthy()).map_or_else(|| id.to_owned(), |n| n.py_str());
            Some(EndpointConfig {
                id: id.to_owned(),
                name,
                url: url.trim_end_matches('/').to_owned(),
                key: e.key.clone(),
                window: e.window.filter(|w| *w > 0),
            })
        })
        .collect()
}

/// An endpoint's key: "$NAME" or "${NAME}", that environment variable's; else as written; None for none.
pub(crate) fn key_of(ep: &EndpointConfig) -> Option<String> {
    let k = ep.key.as_deref().filter(|k| !k.is_empty())?;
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
        .find(|e| e.id == eid)
        .and_then(key_of)
}

/// Where Ollama is: settings.json's ollama_url, else OLLAMA_HOST, else 127.0.0.1:11434, read as Ollama reads it.
pub(crate) fn ollama_url(st: &models::Settings) -> String {
    let raw = st
        .ollama_url
        .clone()
        .filter(|s| !s.is_empty())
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

/// A server's answer nothing's read of (it said it, and that's all).
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub(crate) struct Nothing {}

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
            let err =
                std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "Connection refused");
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

/// A server's JSON answer to url, as T (body: JSON POSTed; method: another verb); an empty answer is T's default.
pub(crate) fn fetch<T: DeserializeOwned + Default>(
    url: &str,
    body: Option<&impl Serialize>,
    timeout: Duration,
    key: Option<&str>,
    method: Option<&str>,
) -> Result<T, Fetch> {
    let agent = agent(timeout, url);
    let method = method.unwrap_or(if body.is_some() { "POST" } else { "GET" });
    let mut req = ureq::http::Request::builder()
        .method(method)
        .uri(url)
        .header("Content-Type", "application/json");
    if let Some(key) = key {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let data = body.map(|b| serde_json::to_vec(b).unwrap()).unwrap_or_default();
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
        /// A server's error, as an OpenAI-compatible one or Ollama says it.
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Failed {
            error: Option<Said>,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Said {
            Object { message: Option<Scalar> },
            Plain(Scalar),
        }
        let said = crate::given::parse::<Failed>(if bytes.is_empty() { b"{}" } else { &bytes })
            .and_then(|f| f.error)
            .and_then(|e| match e {
                Said::Object { message } => message,
                Said::Plain(s) => Some(s),
            })
            .filter(Scalar::truthy)
            .map_or_else(|| status.canonical_reason().unwrap_or("").to_owned(), |s| s.py_str());
        return Err(Fetch::Os(format!("{}: {said}", status.as_u16())));
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| Fetch::Value)?;
    Ok(T::deserialize(parsed).unwrap_or_default())
}

fn unreachable(url: &str, e: &Fetch) -> String {
    let text = match e {
        Fetch::Os(t) => t.clone(),
        Fetch::Value => "Expecting value: line 1 column 1 (char 0)".into(),
    };
    let low = text.to_lowercase();
    if low.contains("refused") {
        say_with("model_providers.not_running", &[("url", url.into())])
    } else if low.contains("timed out") {
        say_with("model_providers.not_answering", &[("url", url.into())])
    } else {
        say_with(
            "model_providers.said",
            &[("url", url.into()), ("why", text.into())],
        )
    }
}

// ---- Ollama

static SHOWN: Mutex<Option<std::collections::HashMap<String, OllamaShow>>> = Mutex::new(None);

/// Ollama's /api/show for a model, as far as it's read.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct OllamaShow {
    #[serde(deserialize_with = "crate::given::lenient")]
    capabilities: Option<Vec<Scalar>>,
    /// Its model's parameters, each by its name (general.architecture, <arch>.context_length, …).
    #[serde(deserialize_with = "crate::given::lenient")]
    pub model_info: BTreeMap<String, crate::localmodels::InfoValue>,
    #[serde(deserialize_with = "crate::given::string")]
    parameters: Option<String>,
}

/// A model Ollama lists (its /api/tags or /api/ps).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct OllamaModel {
    #[serde(deserialize_with = "crate::given::text")]
    name: Option<String>,
    #[serde(deserialize_with = "crate::given::text")]
    model: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub digest: Option<String>,
    #[serde(deserialize_with = "crate::given::whole")]
    pub size: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    pub size_vram: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    pub context_length: Option<i64>,
}

impl OllamaModel {
    /// Its name (its model's where it has none).
    pub fn name(&self) -> Option<String> {
        self.name.clone().or_else(|| self.model.clone())
    }
}

/// Ollama's /api/ps: the models loaded now.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct OllamaPs {
    #[serde(deserialize_with = "crate::given::each")]
    pub models: Vec<OllamaModel>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OllamaVersion {
    #[serde(deserialize_with = "crate::given::string")]
    version: Option<String>,
}

/// What /api/show is asked for.
#[derive(Serialize)]
struct Show<'a> {
    model: &'a str,
}

/// Ollama's /api/show for a model (kept by digest), nothing if it didn't say.
pub(crate) fn ollama_show(url: &str, name: &str, digest: Option<&str>, timeout: Duration) -> OllamaShow {
    if let Some(d) = digest
        && let Some(v) = SHOWN.lock().unwrap().as_ref().and_then(|m| m.get(d))
    {
        return v.clone();
    }
    let Ok(shown) = fetch::<OllamaShow>(&format!("{url}/api/show"), Some(&Show { model: name }), timeout, None, None) else {
        return OllamaShow::default();
    };
    if let Some(d) = digest {
        SHOWN.lock().unwrap().get_or_insert_with(Default::default).insert(d.to_owned(), shown.clone());
    }
    shown
}

/// Each model Ollama has loaded now, by its name: the window it's loaded with.
pub(crate) fn ollama_loaded(url: &str, timeout: Duration) -> BTreeMap<String, Option<i64>> {
    let Ok(ps) = fetch::<OllamaPs>(&format!("{url}/api/ps"), None::<&()>, timeout, None, None) else {
        return BTreeMap::new();
    };
    ps.models.into_iter().map(|m| (m.name().unwrap_or_default(), m.context_length)).collect()
}

fn ollama_window(shown: &OllamaShow, loaded: Option<i64>) -> i64 {
    let trained = shown.model_info.iter().find_map(|(k, v)| match v {
        crate::localmodels::InfoValue::Int(n) if k.ends_with(".context_length") => Some(*n),
        _ => None,
    });
    if let Some(l) = loaded.filter(|l| *l > 0) {
        return l;
    }
    let num_ctx = re(r"(?m)^num_ctx\s+(\d+)")
        .captures(shown.parameters.as_deref().unwrap_or(""))
        .and_then(|c| c[1].parse::<i64>().ok());
    let env = std::env::var("OLLAMA_CONTEXT_LENGTH").ok().and_then(|e| e.parse::<i64>().ok()).filter(|e| *e > 0);
    let window = num_ctx.or(env).unwrap_or(OLLAMA_WINDOW);
    trained.filter(|t| *t != 0).map_or(window, |t| window.min(t))
}

pub(crate) fn ollama_entry(name: &str, shown: &OllamaShow, loaded: Option<i64>, size: Option<i64>) -> Option<ModelEntry> {
    let caps: Vec<String> = shown
        .capabilities
        .as_ref()
        .filter(|c| !c.is_empty())
        .map_or_else(
            || vec!["completion".to_owned()],
            |c| c.iter().filter_map(|x| if let Scalar::Text(t) = x { Some(t.clone()) } else { None }).collect(),
        );
    let has = |c: &str| caps.iter().any(|x| x == c);
    if !has("completion") {
        return None;
    }
    let mut entry = ModelEntry {
        value: format!("ollama/{name}"),
        resolved_model: Some(name.to_owned()),
        display_name: Some(name.to_owned()),
        provider: Some("ollama".into()),
        provider_name: Some("Ollama".into()),
        tools: Some(has("tools")),
        input: Some(if has("vision") { vec!["text".into(), "image".into()] } else { vec!["text".into()] }),
        window: Some(ollama_window(shown, loaded)),
        size: size.filter(|s| *s != 0),
        ..Default::default()
    };
    if has("thinking") {
        entry.thinking = Some(true);
        entry = entry.with_effort();
    }
    Some(entry)
}

fn ollama(st: &models::Settings, timeout: Duration) -> FoundProvider {
    let url = ollama_url(st);
    let mut out = FoundProvider {
        id: "ollama".into(),
        name: "Ollama".into(),
        url: Some(url.clone()),
        ..Default::default()
    };
    let tags = fetch::<OllamaVersion>(&format!("{url}/api/version"), None::<&()>, timeout, None, None)
        .map(|v| {
            out.version = v.version;
        })
        .and_then(|()| fetch::<OllamaPs>(&format!("{url}/api/tags"), None::<&()>, timeout, None, None));
    let tags = match tags {
        Ok(t) => t,
        Err(e) => {
            out.error = Some(unreachable(&url, &e));
            return out;
        }
    };
    let loaded = ollama_loaded(&url, timeout);
    for m in tags.models {
        let Some(name) = m.name() else {
            continue;
        };
        let shown = ollama_show(&url, &name, m.digest.as_deref(), timeout);
        let Some(mut entry) = ollama_entry(&name, &shown, loaded.get(&name).copied().flatten(), m.size) else {
            continue;
        };
        if let Some(digest) = m.digest.clone() {
            entry.digest = Some(digest);
        }
        out.models.push(entry);
    }
    out
}

// ---- OpenAI-compatible servers

/// A model an OpenAI-compatible server lists (its /models' data), with the windows such servers say.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Listed {
    #[serde(deserialize_with = "crate::given::string")]
    id: Option<String>,
    #[serde(deserialize_with = "crate::given::whole")]
    loaded_context_length: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    max_model_len: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    context_length: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    context_window: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    max_context_length: Option<i64>,
    /// Its name as the server gives it (OpenRouter's: "Anthropic: Claude Sonnet 4"), else its id's shown.
    #[serde(deserialize_with = "crate::given::string")]
    name: Option<String>,
    /// The request parameters it takes (OpenRouter's): None where the server doesn't say.
    #[serde(deserialize_with = "crate::given::lenient")]
    supported_parameters: Option<Vec<String>>,
    /// What it reads (OpenRouter's architecture.input_modalities: text, image, file, audio).
    #[serde(deserialize_with = "crate::given::lenient")]
    architecture: Architecture,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Architecture {
    #[serde(deserialize_with = "crate::given::lenient")]
    input_modalities: Option<Vec<String>>,
}

impl Listed {
    /// Whether pi can drive it: it takes tools, where the server says what it takes (OpenRouter lists hundreds of
    /// models, many without tool calling: BaudeInternal#655); one a server says nothing of is offered.
    fn takes_tools(&self) -> bool {
        self.supported_parameters.as_ref().is_none_or(|p| p.iter().any(|p| p == "tools"))
    }

    /// What it reads, as a model entry says it: text, and pictures where the server says it reads them.
    fn input(&self) -> Vec<String> {
        let reads = |kind: &str| self.architecture.input_modalities.as_ref().is_some_and(|m| m.iter().any(|k| k == kind));
        let mut input = vec!["text".to_owned()];
        if reads("image") {
            input.push("image".to_owned());
        }
        input
    }
}

/// An OpenAI-compatible server's /models: its data (None: it isn't one).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Models {
    #[serde(deserialize_with = "crate::given::lenient")]
    data: Option<Vec<crate::given::Lenient<Listed>>>,
}

/// llama.cpp's /props: the window it runs with.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Props {
    #[serde(deserialize_with = "crate::given::lenient")]
    default_generation_settings: Generation,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Generation {
    #[serde(deserialize_with = "crate::given::whole")]
    n_ctx: Option<i64>,
}

fn endpoint_window(listed: &Listed, ep: &EndpointConfig, props: &Props) -> i64 {
    if let Some(w) = ep.window.filter(|w| *w != 0) {
        return w;
    }
    [
        listed.loaded_context_length,
        listed.max_model_len,
        listed.context_length,
        listed.context_window,
        listed.max_context_length,
    ]
    .into_iter()
    .flatten()
    .find(|n| *n > 0)
    .or(props.default_generation_settings.n_ctx.filter(|n| *n > 0))
    .unwrap_or(DEFAULT_WINDOW)
}

pub(crate) fn endpoint(ep: &EndpointConfig, timeout: Duration) -> FoundProvider {
    let pid = format!("openai/{}", ep.id);
    let url = ep.url.as_str();
    let mut out = FoundProvider {
        id: pid.clone(),
        name: ep.name.clone(),
        url: Some(ep.url.clone()),
        ..Default::default()
    };
    let listed = match fetch::<Models>(&format!("{url}/models"), None::<&()>, timeout, key_of(ep).as_deref(), None) {
        Ok(l) => l,
        Err(e) => {
            out.error = Some(unreachable(url, &e));
            return out;
        }
    };
    let Some(data) = listed.data else {
        out.error = Some(say_with("model_providers.not_openai", &[("url", url.into())]));
        return out;
    };
    let props = if url.ends_with("/v1") && ep.window.is_none() {
        fetch::<Props>(&format!("{}/props", &url[..url.len() - 3]), None::<&()>, timeout, None, None).unwrap_or_default()
    } else {
        Props::default()
    };
    let embed = regex::RegexBuilder::new("embed|rerank|whisper|tts")
        .case_insensitive(true)
        .build()
        .unwrap();
    for m in data.iter().map(|m| &m.0) {
        let Some(mid) = m.id.as_deref().filter(|i| !i.is_empty() && !embed.is_match(i)) else {
            continue;
        };
        if !m.takes_tools() {
            continue;
        }
        let shown = m.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(mid);
        out.models.push(ModelEntry {
            value: format!("openai/{}/{mid}", ep.id),
            resolved_model: Some(mid.to_owned()),
            display_name: Some(shown.to_owned()),
            provider: Some(pid.clone()),
            provider_name: Some(ep.name.clone()),
            tools: Some(true),
            input: Some(m.input()),
            window: Some(endpoint_window(m, ep, &props)),
            ..Default::default()
        });
    }
    out
}

// ---- found

/// The providers found on disk, at once: Apple's (macOS) and MLX's.
fn look_here() -> Vec<FoundProvider> {
    let mut out = Vec::new();
    if cfg!(target_os = "macos") {
        let mut apple = models::apple_model();
        apple.provider = Some("apple".into());
        apple.provider_name = Some("Apple".into());
        out.push(FoundProvider {
            id: "apple".into(),
            name: "Apple".into(),
            models: vec![apple],
            error: models::apple_exe()
                .is_none()
                .then(|| say("model_providers.apple_not_built", &[])),
            ..Default::default()
        });
    }
    let missing = models::mlx_missing();
    let mlx: Vec<ModelEntry> = models::downloaded_models()
        .into_iter()
        .map(|mut m| {
            m.provider = Some("mlx".into());
            m.provider_name = Some("MLX".into());
            m
        })
        .collect();
    out.push(FoundProvider {
        id: "mlx".into(),
        name: "MLX".into(),
        models: mlx,
        error: (!missing.is_empty()).then(|| missing.join("; ")),
        ..Default::default()
    });
    out
}

fn spawn_bg(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn_blocking(f);
    } else {
        let _ = std::thread::Builder::new().name(name.into()).spawn(f);
    }
}

/// This machine's providers, looked for now, in ORDER, the endpoints last.
fn look() -> Vec<FoundProvider> {
    let st = settings();
    let pi = models::pi_installed();
    let mut out = look_here();
    let eps = endpoints(&st);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut keys = vec!["ollama".to_owned()];
    {
        let (tx, st) = (tx.clone(), st.clone());
        spawn_bg("provider-ollama", move || {
            let _ = tx.send(("ollama".to_owned(), ollama(&st, TIMEOUT)));
        });
    }
    for e in &eps {
        let (tx, e) = (tx.clone(), e.clone());
        let id = e.id.clone();
        keys.push(id.clone());
        spawn_bg("provider-endpoint", move || {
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
        if p.error.is_none() && !pi && !p.models.is_empty() {
            p.error = Some(NO_PI.into());
        }
        out.push(p);
    }
    out
}

#[derive(Default)]
struct State {
    at: Option<Instant>,
    providers: Option<Vec<FoundProvider>>,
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

#[allow(clippy::type_complexity)]
fn shape(
    ps: &Option<Vec<FoundProvider>>,
) -> Vec<(&str, Option<&str>, Vec<(&str, Option<bool>, Option<&str>)>)> {
    ps.iter()
        .flatten()
        .map(|p| {
            (
                p.id.as_str(),
                p.error.as_deref(),
                p.models
                    .iter()
                    .map(|m| (m.value.as_str(), m.tools, m.digest.as_deref()))
                    .collect(),
            )
        })
        .collect()
}

fn publish(now: Vec<FoundProvider>) {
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
/// the server's lock right after the host starts (its start: off the lock). The rest of the look on its task.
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

/// This machine's providers as last found, looked for again off-thread once they're max_age old (zero: now).
/// wait: for what's found, at most WAIT from when the look began (the whole look, asked to be now).
pub(crate) fn found(wait: bool, max_age: Duration) -> Vec<FoundProvider> {
    let mut st = STATE.lock().unwrap();
    let stale = st
        .at
        .is_none_or(|at| max_age.is_zero() || at.elapsed() >= max_age);
    if stale && !st.looking {
        st.looking = true;
        st.started = Some(Instant::now());
        spawn_bg("providers", look_thread);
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
pub(crate) fn usable(providers: &[FoundProvider], tools: bool) -> Vec<FoundProvider> {
    providers
        .iter()
        .filter_map(|p| {
            let ms: Vec<ModelEntry> = p
                .models
                .iter()
                .filter(|m| !tools || m.tools.unwrap_or(true))
                .cloned()
                .collect();
            (!ms.is_empty() && p.error.as_deref().is_none_or(str::is_empty)).then(|| {
                FoundProvider {
                    models: ms,
                    ..p.clone()
                }
            })
        })
        .collect()
}

/// The models besides Claude's this machine runs now (models.runnable_models), as last found.
/// Never waits, nor looks under the caller's lock: what the last look found (a look begun off-lock when it's
/// stale; the first one publishes what's on disk at once, and heads are told when it changes).
pub(crate) fn runnable() -> Vec<ModelEntry> {
    usable(&found(false, MAX_AGE), false)
        .into_iter()
        .flat_map(|p| p.models)
        .collect()
}

/// This machine's providers that run models now, as another host is told of them. Waits for a look (blocking: off
/// the server's lock).
pub(crate) fn local_providers() -> Vec<wire::Provider> {
    let found_now: Vec<FoundProvider> = found(true, MAX_AGE)
        .into_iter()
        .map(|mut p| {
            if p.error.as_deref() == Some(NO_PI) {
                p.error = None;
            }
            p
        })
        .collect();
    usable(&found_now, false)
        .into_iter()
        .map(|p| {
            let id = p.id.clone();
            let kind = if id.starts_with("openai/") {
                "openai".to_owned()
            } else {
                id.clone()
            };
            let base = match kind.as_str() {
                "ollama" => p.url.as_deref().map(|u| format!("{u}/v1")),
                "openai" => p.url.clone(),
                "mlx" => Some(crate::mlxserver::base_url()),
                _ => None,
            };
            let ms: Vec<wire::ProviderModel> = p
                .models
                .into_iter()
                .map(|m| {
                    let display = m.display_or_value().to_owned();
                    let mid = m
                        .resolved_model
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&m.value)
                        .to_owned();
                    let window = m
                        .window
                        .filter(|w| *w != 0)
                        .or_else(|| (kind == "mlx").then_some(models::MLX_WINDOW));
                    let thinking = m.thinking == Some(true) || m.supports_effort == Some(true);
                    wire::ProviderModel {
                        value: m.value,
                        display_name: Some(display),
                        id: Some(mid),
                        tools: Some(m.tools.unwrap_or(true)),
                        input: Some(
                            m.input
                                .filter(|i| !i.is_empty())
                                .unwrap_or_else(|| vec!["text".into()]),
                        ),
                        window: window.map(Into::into),
                        thinking: Some(thinking),
                        version: m.version,
                        digest: m.digest,
                    }
                })
                .collect();
            wire::Provider {
                id,
                kind: Some(kind),
                name: Some(p.name),
                http: Some(base.as_deref().is_some_and(|s| !s.is_empty())),
                base_url: Some(base),
                models: Some(ms),
            }
        })
        .collect()
}

/// A deps probe's count (ollama: its models while it answers; mlx: the MLX models downloaded here), None: not ready.
pub(crate) fn probe(name: &str) -> Option<i64> {
    match name {
        "ollama" => match fetch::<OllamaPs>(&format!("{}/api/tags", ollama_url(&settings())), None::<&()>, TIMEOUT, None, None) {
            Ok(tags) => Some(tags.models.len() as i64),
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
pub(crate) fn local_models(chats: &[crate::localmodels::LocalChat]) -> Vec<baude_wire::types::TelemetryLocalModel> {
    crate::localmodels::loaded(chats)
}

/// A body read in chunks of at most `size` (a provider's answer, as it comes).
pub(crate) fn read_chunk(reader: &mut impl Read, size: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0; size];
    let n = reader.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

// ---- a served model, as pi-claude runs it

/// What serves a model pi-claude runs that isn't MLX's: Ollama, or an OpenAI-compatible endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Served {
    Ollama,
    OpenAi,
}

/// How pi-claude runs a model of Ollama's or an endpoint's (resolve): the id its server knows it by (repo), what it
/// can do, its server (url; base_url, its /v1) and key; error where its server isn't there, or hasn't it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Resolved {
    pub value: String,
    pub repo: String,
    pub display_name: String,
    pub input: Vec<String>,
    pub thinking: bool,
    pub tools: bool,
    pub window: i64,
    pub provider: String,
    pub kind: Served,
    pub url: String,
    pub base_url: String,
    pub api_key: String,
    pub error: Option<String>,
}

/// Another member's provider that serves HTTP, as an endpoint here (its host process's proxy), as the host process
/// tells what runs here of them in mesh-endpoints.json.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub(crate) struct MeshEndpoint {
    pub id: String,
    pub name: Option<String>,
    pub provider_name: Option<String>,
    pub host_name: Option<String>,
    pub url: String,
    pub key: Option<String>,
    pub models: Vec<MeshModel>,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub(crate) struct MeshModel {
    pub id: Option<String>,
    pub value: Option<String>,
    pub window: Option<i64>,
    pub tools: Option<bool>,
    pub input: Option<Vec<String>>,
    /// Whether it thinks (only true says so).
    #[serde(deserialize_with = "crate::given::flag")]
    pub thinking: Option<bool>,
}

/// Another member's provider that serves no API (Apple's), its models run there as agents.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub(crate) struct MeshAgents {
    pub provider: Option<String>,
    pub provider_name: Option<String>,
    pub host: String,
    pub host_name: Option<String>,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct MeshKept {
    pid: Option<i32>,
    #[serde(deserialize_with = "crate::given::each")]
    endpoints: Vec<MeshEndpoint>,
    #[serde(deserialize_with = "crate::given::each")]
    agents: Vec<MeshAgents>,
}

/// mesh-endpoints.json in this machine's runtime folder, while the host process that keeps it is alive.
fn mesh_kept() -> MeshKept {
    let path = std::env::var_os("BAUDE_SOCKET")
        .map(std::path::PathBuf::from)
        .and_then(|s| s.parent().map(Path::to_owned))
        .unwrap_or_else(crate::state::runtime_dir)
        .join("mesh-endpoints.json");
    let kept: MeshKept = std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if kept.pid.is_some_and(crate::mlxserver::pid_alive) {
        kept
    } else {
        MeshKept::default()
    }
}

/// The mesh's endpoints here (Python's mesh_endpoints): those with an id and an http(s) url.
pub(crate) fn mesh_endpoints() -> Vec<MeshEndpoint> {
    let id_re = re(r"^[a-z0-9][a-z0-9_-]{0,30}$");
    mesh_kept()
        .endpoints
        .into_iter()
        .filter(|e| {
            id_re.is_match(&e.id) && (e.url.starts_with("http://") || e.url.starts_with("https://"))
        })
        .map(|mut e| {
            if e.provider_name.as_deref().is_none_or(str::is_empty)
                || e.host_name.as_deref().is_none_or(str::is_empty)
            {
                // (a host process that names them only as "Ollama on studio")
                let said = e.name.clone().unwrap_or_else(|| e.id.clone());
                let (p, h) = said.rsplit_once(" on ").unwrap_or(("", &said));
                e.provider_name = Some(p.to_owned());
                e.host_name = Some(h.to_owned());
            }
            e.url = e.url.trim_end_matches('/').to_owned();
            e.models.retain(|m| m.id.is_some());
            e
        })
        .collect()
}

fn mesh_agents() -> Vec<MeshAgents> {
    mesh_kept()
        .agents
}

fn provider_names(inner: &str) -> &str {
    match inner {
        "apple" => "Apple",
        "mlx" => "MLX",
        "ollama" => "Ollama",
        other => other,
    }
}

/// (its host's name, None for this machine; its own name) of a provider: ("studio", "Ollama") for another host's in
/// the mesh, (None, "MLX") for this machine's.
pub(crate) fn where_is(pid: &str) -> (Option<String>, String) {
    if let Some(rest) = pid.strip_prefix(models::AGENT) {
        let (member, inner) = rest.split_once('/').unwrap_or((rest, ""));
        let host = mesh_agents()
            .into_iter()
            .find(|a| a.provider.as_deref() == Some(pid))
            .map(|a| a.host_name.unwrap_or(a.host))
            .unwrap_or_else(|| member.chars().take(8).collect());
        return (Some(host), provider_names(inner).to_owned());
    }
    if let Some(eid) = pid.strip_prefix("openai/") {
        if let Some(ep) = mesh_endpoints().into_iter().find(|e| e.id == eid) {
            let host = ep.host_name.unwrap_or_default();
            let name = ep
                .provider_name
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| host.clone());
            return (Some(host), name);
        }
        if let Some(c) = re(r"^mesh-([a-z0-9]+)-(.+)$").captures(eid) {
            return (Some(c[1].to_owned()), c[2].to_owned());
        }
        let name = endpoints(&settings())
            .into_iter()
            .find(|e| e.id == eid)
            .map_or_else(|| eid.to_owned(), |e| e.name);
        return (None, name);
    }
    (None, provider_names(pid).to_owned())
}

/// How pi-claude runs a model of Ollama's (ollama/<name>) or an endpoint's (openai/<endpoint>/<id>), its server
/// asked now; None for any other model.
pub(crate) fn resolve(value: &str, timeout: Duration) -> Option<Resolved> {
    if let Some(name) = value.strip_prefix("ollama/") {
        let url = ollama_url(&settings());
        let mut out = Resolved {
            value: value.to_owned(),
            repo: name.to_owned(),
            display_name: name.to_owned(),
            input: vec!["text".into()],
            thinking: false,
            tools: true,
            window: OLLAMA_WINDOW,
            provider: "ollama".into(),
            kind: Served::Ollama,
            base_url: format!("{url}/v1"),
            url: url.clone(),
            api_key: "ollama".into(),
            error: None,
        };
        let shown = match fetch::<OllamaShow>(&format!("{url}/api/show"), Some(&Show { model: name }), timeout, None, None) {
            Ok(s) => s,
            Err(e) => {
                let lacks = matches!(&e, Fetch::Os(t) if t.contains("not found"));
                out.error = Some(if lacks {
                    say_with("model_providers.ollama_lacks", &[("name", name.into())])
                } else {
                    say_with(
                        "model_providers.ollama_unreachable",
                        &[("why", (unreachable(&url, &e)).into())],
                    )
                });
                return Some(out);
            }
        };
        let loaded = ollama_loaded(&url, timeout);
        let Some(entry) = ollama_entry(name, &shown, loaded.get(name).copied().flatten(), None) else {
            out.error = Some(say_with("model_providers.only_embeds", &[("name", name.into())]));
            return Some(out);
        };
        if let Some(input) = entry.input.filter(|i| !i.is_empty()) {
            out.input = input;
        }
        out.tools = entry.tools.unwrap_or(true);
        out.window = entry.window.unwrap_or(OLLAMA_WINDOW);
        out.thinking = entry.thinking == Some(true) || entry.supports_effort == Some(true);
        return Some(out);
    }
    let rest = value.strip_prefix("openai/")?;
    let (eid, mid) = rest.split_once('/')?;
    let pid = format!("openai/{eid}");
    let mut out = Resolved {
        value: value.to_owned(),
        repo: mid.to_owned(),
        display_name: mid.to_owned(),
        input: vec!["text".into()],
        thinking: false,
        tools: true,
        window: DEFAULT_WINDOW,
        provider: pid,
        kind: Served::OpenAi,
        url: String::new(),
        base_url: String::new(),
        api_key: "none".into(),
        error: None,
    };
    let local = endpoints(&settings()).into_iter().find(|e| e.id == eid);
    let mesh = || mesh_endpoints().into_iter().find(|e| e.id == eid);
    if let Some(ep) = local {
        let there = endpoint(&ep, timeout);
        if let Some(listed) = there
            .models
            .iter()
            .find(|m| m.resolved_model.as_deref() == Some(mid))
        {
            if let Some(input) = listed.input.clone().filter(|i| !i.is_empty()) {
                out.input = input;
            }
            out.thinking = listed.thinking == Some(true);
            out.tools = listed.tools.unwrap_or(true);
            out.window = listed
                .window
                .filter(|w| *w != 0)
                .or_else(|| ep.window.filter(|w| *w != 0))
                .unwrap_or(DEFAULT_WINDOW);
        } else {
            out.window = ep.window.filter(|w| *w != 0).unwrap_or(DEFAULT_WINDOW);
        }
        out.url = ep.url.clone();
        out.base_url = out.url.clone();
        out.api_key = key_of(&ep).unwrap_or_else(|| "none".into());
        out.error = there
            .error
            .filter(|e| !e.is_empty())
            .map(|e| format!("{} {e}", ep.name));
    } else if let Some(ep) = mesh() {
        // (another host's, in the mesh: what it said of the model, its server asked there)
        let listed = ep.models.iter().find(|m| m.id.as_deref() == Some(mid));
        if let Some(m) = listed {
            if let Some(i) = m.input.clone().filter(|i| !i.is_empty()) {
                out.input = i;
            }
            out.thinking = m.thinking == Some(true);
            out.tools = m.tools.unwrap_or(true);
            out.window = m.window.filter(|w| *w != 0).unwrap_or(DEFAULT_WINDOW);
        }
        out.url = ep.url.clone();
        out.base_url = ep.url.clone();
        out.api_key = ep
            .key
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| "none".into());
    } else {
        out.error = Some(say_with(
            "model_providers.no_endpoint",
            &[("endpoint", eid.into())],
        ));
    }
    Some(out)
}

#[cfg(test)]
mod openrouter_listing_tests {
    #[test]
    fn a_listing_says_whether_a_model_takes_tools_and_what_it_reads() {
        let listed: super::Models = serde_json::from_str(
            r#"{"data": [
                {"id": "anthropic/claude-sonnet-4", "name": "Anthropic: Claude Sonnet 4", "context_length": 200000,
                 "supported_parameters": ["tools", "tool_choice", "max_tokens"],
                 "architecture": {"input_modalities": ["text", "image"]}},
                {"id": "some/base-model", "supported_parameters": ["max_tokens"]},
                {"id": "local-llama"}
            ]}"#,
        )
        .unwrap();
        let data: Vec<&super::Listed> = listed.data.as_ref().unwrap().iter().map(|m| &m.0).collect();
        assert!(data[0].takes_tools() && !data[1].takes_tools() && data[2].takes_tools());
        assert_eq!(data[0].input(), ["text", "image"]);
        assert_eq!(data[2].input(), ["text"]);
        assert_eq!(data[0].name.as_deref(), Some("Anthropic: Claude Sonnet 4"));
    }
}
