//! What runs models on this host, looked at and set up (model_setup, Meta's tools for it): what's there in words,
//! Ollama's models checked and removed, an MLX model or an OpenAI-compatible server added to settings.json, a model
//! copied from another host in the mesh, Apple's adapter built. What can't be undone, takes a while or sends a key
//! is answered with a question first (ask); the app puts it to the user and sends the request again with go.

use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};

use crate::{
    endpoints::{self, Entry},
    hostops::Failure,
    modelfiles::{self, Where},
    models,
    providers::{self, EndpointConfig, Fetch},
    wording::{say, say_with},
};

/// The most a model has to load and answer, checked.
const CHECK_WAIT: Duration = Duration::from_secs(300);
/// The macOS apple-claude's Package.swift needs.
const APPLE_NEEDS: (u32, u32) = (26, 4);
/// A window too small for an agent's tools.
const SMALL_WINDOW: i64 = 8192;
/// How many of a build's last lines are kept.
const LOG_LINES: usize = 12;

type Answer = Result<wire::ModelSetupReply, Failure>;

/// A model_setup request, answered (on a blocking thread: it asks servers).
pub(crate) fn answer(asked: &wire::ModelSetup) -> Answer {
    use wire::ModelSetupWhat as What;
    match asked.what {
        What::Report => Ok(said(report())),
        What::List => list(&named(asked)),
        What::Check => check(&one(asked)?),
        What::Remove => remove(asked),
        What::AddMlx => add_mlx(asked),
        What::AddServer => add_server(asked),
        What::TakeOut => take_out(&text(&asked.id)),
        What::Where => where_is(asked),
        What::Copy => copy(asked),
        What::BuildApple => build_apple(asked),
        What::Job => job(&text(&asked.id)),
    }
}

fn said(text: impl Into<String>) -> wire::ModelSetupReply {
    wire::ModelSetupReply { said: Some(Some(text.into())), ..Default::default() }
}

/// The question to put to the user first, unless it's the one they've said yes to: with all that it stands for (what
/// the question itself doesn't say: a model's files, a server's whole URL), so a yes is only ever to what's then done.
fn unagreed(asked: &wire::ModelSetup, question: String, button: &str, all: &impl Serialize) -> Option<wire::ModelSetupReply> {
    let all = serde_json::to_string(&(&question, all)).unwrap_or_default();
    let token = hex::encode(ring::digest::digest(&ring::digest::SHA256, all.as_bytes()).as_ref());
    (text(&asked.agreed) != token).then(|| wire::ModelSetupReply {
        ask: Some(Some(question)),
        token: Some(Some(token)),
        button: Some(Some(say(button, &[]))),
        ..Default::default()
    })
}

fn text(field: &Option<Option<String>>) -> String {
    field.as_ref().and_then(Option::as_ref).map(|s| s.trim().to_owned()).unwrap_or_default()
}

fn named(asked: &wire::ModelSetup) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in asked.models.iter().flatten().flatten().map(|m| m.trim()).filter(|m| !m.is_empty()) {
        if !out.iter().any(|m| m == name) {
            out.push(name.to_owned());
        }
    }
    out
}

fn one(asked: &wire::ModelSetup) -> Result<String, Failure> {
    named(asked).into_iter().next().ok_or_else(|| Failure::value("Name the model."))
}

/// A size as it's said: 4.7 GB.
fn size(bytes: u64) -> String {
    let n = bytes as f64;
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} KB", n / 1e3),
        1_000_000..1_000_000_000 => format!("{:.0} MB", n / 1e6),
        _ => format!("{:.1} GB", n / 1e9),
    }
}

// ---- the report

/// What runs models here, a line or a few for each.
fn report() -> String {
    let found = providers::found(true, Duration::ZERO);
    let of = |id: &str| found.iter().find(|p| p.id == id);
    let mut lines = Vec::new();

    let installed = ollama_installed();
    let at = (!installed.is_empty()).then(|| installed.join(", "));
    match of("ollama") {
        Some(o) if o.version.is_some() => {
            let place = at.map(|a| format!(" (installed: {a})")).unwrap_or_default();
            let url = o.url.as_deref().unwrap_or_default();
            let version = o.version.as_deref().unwrap_or_default();
            let trouble = o.error.as_ref().map(|e| format!("; can't run chats yet: {e}")).unwrap_or_default();
            lines.push(format!("Ollama {version}: running at {url}{place}; {}{trouble}", counted(o.models.len())));
            for m in &o.models {
                let window = m.window.unwrap_or_default();
                let mut notes = Vec::new();
                if let Some(bytes) = m.size.and_then(|s| u64::try_from(s).ok()) {
                    notes.push(size(bytes));
                }
                let small = if window < SMALL_WINDOW { " (too small for an agent's tools: raise Ollama's context length)" } else { "" };
                notes.push(format!("window {window}{small}"));
                notes.push(if m.tools == Some(true) { "tools" } else { "no tools" }.into());
                if m.thinking == Some(true) {
                    notes.push("thinks".into());
                }
                if m.input.iter().flatten().any(|i| i == "image") {
                    notes.push("sees images".into());
                }
                lines.push(format!("  {}: {}", m.resolved_model.as_deref().unwrap_or(&m.value), notes.join(", ")));
            }
        }
        o => match at {
            Some(at) => {
                let why = o.and_then(|o| o.error.clone()).unwrap_or_else(|| "isn't running".into());
                lines.push(format!("Ollama: installed ({at}) but {why}: the user opens it (or runs ollama serve)"));
            }
            None => lines.push("Ollama: not installed (ollama.com/download: the user installs it)".into()),
        },
    }

    let trouble = of("mlx").and_then(|p| p.error.as_ref()).map(|e| format!("can't run yet: {e}; ")).unwrap_or_default();
    let listed = models::mlx_list();
    let own: Vec<String> = listed
        .iter()
        .filter(|m| m.found.is_none())
        .map(|m| {
            let here = if models::is_downloaded(&m.repo) { "downloaded" } else { "not downloaded" };
            format!("{} ({here})", m.display_name.as_deref().unwrap_or(&m.value))
        })
        .collect();
    lines.push(format!("MLX: {trouble}{}", if own.is_empty() { "no models named".into() } else { own.join(", ") }));
    let extra: Vec<String> = models::downloaded()
        .iter()
        .filter(|d| listed.iter().all(|m| m.found.is_some() || m.repo != d.repo))
        .map(|d| format!("{} ({}, {}{})", d.repo, d.place, size(d.size), if d.vision { ", sees images" } else { "" }))
        .collect();
    if !extra.is_empty() {
        lines.push(format!("  also downloaded, listed as found (add_mlx_model names one, or says it thinks): {}", extra.join(", ")));
    }
    let dirs: String = models::mlx_dirs().iter().map(|d| format!(", {}", d.display())).collect();
    lines.push(format!("  looked for in: the Hugging Face cache ({}){dirs}", models::hf_hub().display()));

    if cfg!(target_os = "macos") {
        lines.extend(apple_lines());
    }
    lines.extend(jobs().iter().filter(|j| matches!(j.kind, JobKind::Copy { .. })).map(Job::line));
    let hosts = modelfiles::hosts();
    if !hosts.is_empty() {
        let mut names: Vec<&str> = hosts.iter().map(|h| h.name.as_str()).collect();
        names.sort_unstable();
        lines.push(format!("Other hosts with models (fetch_model copies one here; model_files says where its files are): {}", names.join(", ")));
    }
    let mut servers = found.iter().filter(|p| p.id.starts_with("openai/")).peekable();
    if servers.peek().is_none() {
        lines.push("OpenAI-compatible servers: none added (add_endpoint)".into());
    }
    for p in servers {
        let state = p.error.clone().unwrap_or_else(|| format!("{}: {}", counted(p.models.len()), models_said(&p.models, 10)));
        lines.push(format!("{} ({}): {state}", p.name, p.url.as_deref().unwrap_or_default()));
    }
    lines.join("\n")
}

fn counted(models: usize) -> String {
    format!("{models} model{}", if models == 1 { "" } else { "s" })
}

fn models_said(list: &[models::ModelEntry], most: usize) -> String {
    let names: Vec<&str> = list.iter().take(most).map(|m| m.resolved_model.as_deref().unwrap_or(&m.value)).collect();
    if names.is_empty() { "none yet".into() } else { names.join(", ") }
}

/// Where Ollama's installed here: its command, its app.
fn ollama_installed() -> Vec<String> {
    let usual = ["/usr/local/bin/ollama", "/opt/homebrew/bin/ollama"].map(PathBuf::from);
    let exe = models::which("ollama").or_else(|| usual.into_iter().find(|p| models::executable(p)));
    let apps = [PathBuf::from("/Applications/Ollama.app"), crate::state::expand("~/Applications/Ollama.app")];
    let app = apps.into_iter().find(|p| cfg!(target_os = "macos") && p.is_dir());
    exe.into_iter().chain(app).map(|p| p.display().to_string()).collect()
}

// ---- Ollama's models

#[derive(Serialize)]
struct Generate<'a> {
    model: &'a str,
    prompt: &'a str,
    stream: bool,
    options: GenerateOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep_alive: Option<u32>,
}

#[derive(Serialize)]
struct GenerateOptions {
    num_predict: u32,
}

#[derive(Serialize)]
struct Embed<'a> {
    model: &'a str,
    input: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep_alive: Option<u32>,
}

#[derive(Serialize)]
struct Named<'a> {
    model: &'a str,
}

/// Ollama's models here, by the names it has them by, each with its size; or that it isn't there.
fn ollama_models() -> Result<Vec<(String, u64)>, Failure> {
    let url = providers::ollama_url(&models::settings());
    let tags: providers::OllamaPs = providers::fetch(&format!("{url}/api/tags"), None::<&()>, providers::TIMEOUT, None, None)
        .map_err(|e| Failure::value(format!("Ollama {}.", providers::unreachable(&url, &e))))?;
    let size = |m: &providers::OllamaModel| m.size.and_then(|s| u64::try_from(s).ok()).unwrap_or(0);
    Ok(tags.models.iter().filter_map(|m| Some((m.name()?, size(m)))).collect())
}

/// Models as Ollama names them (qwen3 for qwen3:latest), each with its size; those it hasn't got: an error.
fn resolved(asked: &[String], have: Vec<(String, u64)>) -> Result<Vec<(String, u64)>, Failure> {
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut missing = Vec::new();
    for name in asked {
        let latest = format!("{name}:latest");
        match have.iter().find(|(n, _)| n == name).or_else(|| have.iter().find(|(n, _)| *n == latest)) {
            Some(m) if out.contains(m) => {}
            Some(m) => out.push(m.clone()),
            None => missing.push(name.as_str()),
        }
    }
    if missing.is_empty() {
        return Ok(out);
    }
    let names: Vec<&str> = have.iter().map(|(n, _)| n.as_str()).collect();
    let has = if names.is_empty() { "none".into() } else { names.join(", ") };
    Err(Failure::value(format!("Ollama has no {}: it has {has}.", missing.join(", "))))
}

fn list(asked: &[String]) -> Answer {
    let have = ollama_models()?;
    let picked = if asked.is_empty() { have } else { resolved(asked, have)? };
    Ok(wire::ModelSetupReply { names: Some(Some(picked.into_iter().map(|(n, _)| n).collect())), ..Default::default() })
}

/// One of Ollama's models loaded for a one-token reply (or an embedding, where that's all it gives), and let go of
/// again if it wasn't loaded.
fn check(name: &str) -> Answer {
    use wire::ModelSetupReplyVerdict as Verdict;
    let url = providers::ollama_url(&models::settings());
    let reply = |verdict: Verdict, why: Option<String>| {
        Ok(wire::ModelSetupReply { verdict: Some(Some(verdict)), said: Some(why), ..Default::default() })
    };
    let keep_alive = (!providers::ollama_loaded(&url, providers::TIMEOUT).contains_key(name)).then_some(0);
    let shown = providers::ollama_show(&url, name, None, providers::TIMEOUT);
    // (one it can't read says nothing of itself: asked to talk, Ollama says why)
    let caps = shown.known().unwrap_or_default();
    let talk = Generate { model: name, prompt: "Say OK.", stream: false, options: GenerateOptions { num_predict: 1 }, keep_alive };
    let embed = Embed { model: name, input: "OK", keep_alive };
    let mut end = if caps.is_empty() || caps.iter().any(|c| *c == "completion") {
        answered(&format!("{url}/api/generate"), &talk)
    } else {
        Err(NO_TALK.into())
    };
    if end.as_ref().is_err_and(|e| e.contains(NO_TALK)) {
        end = answered(&format!("{url}/api/embed"), &embed);
    }
    match end {
        Ok(()) => reply(Verdict::Works, None),
        Err(e) if models_fault(&e) => reply(Verdict::Unhealthy, Some(e)),
        Err(e) => reply(Verdict::Unsure, Some(e)),
    }
}

/// Whether Ollama itself said it can't run the model. Anything else (no memory for it now, Ollama busy, gone, or
/// still loading it, a sign-in wanted) is no fault of the model's.
fn models_fault(error: &str) -> bool {
    let own = ["400: ", "404: ", "500: "].iter().any(|status| error.starts_with(status));
    own && !["memory", "insufficient", "timed out", "refused", "reset"].iter().any(|w| error.to_lowercase().contains(w))
}

/// What Ollama says of a model that only embeds, asked to talk.
const NO_TALK: &str = "does not support generate";

/// Something asked of Ollama that takes a model loaded, only whether it was answered kept.
fn answered(url: &str, body: &impl Serialize) -> Result<(), String> {
    providers::fetch::<providers::Nothing>(url, Some(body), CHECK_WAIT, None, None).map(|_| ()).map_err(why)
}

pub(crate) fn why(e: Fetch) -> String {
    match e {
        Fetch::Os(text) => text,
        Fetch::Value => "its answer couldn't be read".into(),
    }
}

fn remove(asked: &wire::ModelSetup) -> Answer {
    let names = named(asked);
    if names.is_empty() {
        return Err(Failure::value("Name the models to remove."));
    }
    let picked = resolved(&names, ollama_models()?)?;
    let listed: Vec<String> =
        picked.iter().map(|(n, bytes)| if *bytes == 0 { n.clone() } else { format!("{n} ({})", size(*bytes)) }).collect();
    let n = picked.len() as i64;
    let question = say_with("meta_asks.remove_models", &[("n", n.into()), ("models", listed.join(", ").into())]);
    if let Some(ask) = unagreed(asked, question, "common.remove", &picked) {
        return Ok(ask);
    }
    let url = providers::ollama_url(&models::settings());
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    for (name, _) in &picked {
        match delete(&url, name) {
            Ok(()) => done.push(name.as_str()),
            Err(e) => failed.push(format!("{name} ({e})")),
        }
    }
    providers::found(false, Duration::ZERO);
    let mut out = if done.is_empty() { "Nothing was removed.".into() } else { format!("Removed {}.", done.join(", ")) };
    if !failed.is_empty() {
        out += &format!(" Not removed: {}.", failed.join("; "));
    }
    Ok(said(out))
}

pub(crate) fn delete(url: &str, name: &str) -> Result<(), String> {
    providers::fetch::<providers::Nothing>(&format!("{url}/api/delete"), Some(&Named { model: name }), Duration::from_secs(60), None, Some("DELETE"))
        .map(|_| ())
        .map_err(why)
}

// ---- added to settings.json

fn add_mlx(asked: &wire::ModelSetup) -> Answer {
    let repo = text(&asked.repo);
    let Some(found) = models::downloaded().into_iter().find(|m| m.repo == repo) else {
        return Err(Failure::value(format!("No MLX model {repo:?} is downloaded: local_models lists those that are.")));
    };
    let listed = models::mlx_list();
    let was = listed.iter().find(|m| m.repo == repo);
    if was.is_some_and(|m| m.found.is_none()) {
        return Err(Failure::value(format!("{repo} is one of MLX's models already.")));
    }
    // (listed as found already: its value kept, for the chats on it)
    let again = Some(text(&asked.id)).filter(|id| !id.is_empty());
    let value = again.clone().or_else(|| was.map(|m| m.value.clone())).unwrap_or_else(|| models::slug(&found.name));
    let taken: Vec<String> = listed.iter().filter(|m| m.repo != repo).map(|m| m.value.clone()).collect();
    let name = Some(text(&asked.name)).filter(|n| !n.is_empty()).unwrap_or(found.name);
    let value = endpoints::put(again.is_some(), &taken, Entry::Mlx {
        value,
        repo,
        name: name.clone(),
        vision: found.vision,
        thinking: asked.thinking.flatten().unwrap_or(false),
    })?;
    Ok(wire::ModelSetupReply {
        id: Some(Some(value.clone())),
        added: Some(Some(name.clone())),
        ..said(format!("Added {name} ({value}) to MLX's models: it's in the model pickers now. MLX's server loads it when it's first asked."))
    })
}

fn add_server(asked: &wire::ModelSetup) -> Answer {
    let (name, given) = (text(&asked.name), text(&asked.url));
    let given = given.trim_end_matches('/');
    let key_env = text(&asked.key_env).trim_start_matches('$').to_owned();
    let parsed = url::Url::parse(given).ok().filter(|u| matches!(u.scheme(), "http" | "https"));
    let Some((url, host)) = parsed.as_ref().and_then(|u| Some((u, u.host_str()?))).filter(|_| !name.is_empty()) else {
        return Err(Failure::value("An endpoint needs a name, and its URL (http:// or https://, to its /v1)."));
    };
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err(Failure::value("Give the URL with no name, password or query in it: a key goes in key_env."));
    }
    let good = key_env.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !key_env.starts_with(|c: char| c.is_ascii_digit());
    if !key_env.is_empty() && (!good || std::env::var_os(&key_env).is_none()) {
        return Err(Failure::value(format!(
            "key_env is the name of an environment variable here that holds the key (not the key): there's no {key_env:?}."
        )));
    }
    // (a server elsewhere, or a key sent: the user's to say)
    if !key_env.is_empty() || !providers::local_url(given) {
        let place = url.port().map_or_else(|| host.to_owned(), |p| format!("{host}:{p}"));
        let mut with = vec![("name", name.as_str().into()), ("where", place.into())];
        let key = if key_env.is_empty() {
            "meta_asks.add_server"
        } else {
            with.push(("variable", key_env.as_str().into()));
            "meta_asks.add_server_key"
        };
        if let Some(ask) = unagreed(asked, say_with(key, &with), "common.add", &given) {
            return Ok(ask);
        }
    }
    let again = text(&asked.id).strip_prefix("openai/").map(str::to_owned);
    let words: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let words = words.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let short = words[..words.len().min(24)].trim_end_matches('-');
    let base = if short.is_empty() { "server" } else { short };
    let mut ep = EndpointConfig {
        id: again.clone().unwrap_or_else(|| base.to_owned()),
        name: name.clone(),
        url: given.to_owned(),
        key: (!key_env.is_empty()).then(|| format!("${key_env}")),
        window: asked.window.clone().flatten().and_then(|w| w.as_i64()).filter(|w| *w > 0),
    };
    let mut there = providers::endpoint(&ep, providers::TIMEOUT);
    if there.error.is_some() && !given.ends_with("/v1") {
        ep.url = format!("{given}/v1");
        there = providers::endpoint(&ep, providers::TIMEOUT);
    }
    if let Some(error) = there.error {
        return Err(Failure::value(format!("{name} {error}: not added.")));
    }
    let text = format!("Added {name} at {}; its models: {}. It's a provider in the pickers now.", ep.url, models_said(&there.models, 12));
    let id = format!("openai/{}", endpoints::put(again.is_some(), &[], Entry::Server(ep))?);
    Ok(wire::ModelSetupReply { id: Some(Some(id)), added: Some(Some(name)), ..said(text) })
}

fn take_out(id: &str) -> Answer {
    endpoints::take_out(id)?;
    Ok(said("Taken out."))
}

// ---- a model's files

fn kind_of(asked: &wire::ModelSetup) -> Option<modelfiles::Kind> {
    match asked.kind.as_ref().and_then(Option::as_ref)? {
        wire::ModelSetupKind::Ollama => Some(modelfiles::Kind::Ollama),
        wire::ModelSetupKind::Mlx => Some(modelfiles::Kind::Mlx),
    }
}

fn where_is(asked: &wire::ModelSetup) -> Answer {
    let (model, host) = (one(asked)?, text(&asked.host));
    if modelfiles::is_here(&host) {
        return Ok(said(files_said(&modelfiles::here(&model, kind_of(asked)).map_err(Failure::value)?, "this machine")));
    }
    let member = modelfiles::member_of(&host).map_err(Failure::value)?;
    let found = modelfiles::there(&member, &model, kind_of(asked)).map_err(Failure::value)?;
    Ok(said(files_said(&found, &member.name)))
}

/// Where a model's files are, in words.
fn files_said(found: &Where, host: &str) -> String {
    let mut lines = Vec::new();
    match found {
        Where::Ollama(m) => {
            lines.push(format!("Ollama model {} on {host}, {}: Ollama's models folder {}", m.name, size(m.size), m.dir.display()));
            lines.push(format!("  manifest: {}", m.manifest.display()));
            lines.extend(m.blobs.iter().map(|b| {
                let size = b.size.map_or_else(|| "missing".into(), |s| format!("{s} bytes"));
                format!("  blob: {} ({size})", b.path.display())
            }));
            lines.push("  (copied to the same places under another Ollama's models folder, that Ollama lists it)".into());
        }
        Where::Mlx(m) => {
            lines.push(format!("MLX model {} on {host}, {}: snapshot {}", m.repo, size(m.size), m.dir.display()));
            lines.extend(m.files.iter().map(|f| format!("  {} ({} bytes)", f.name, f.size)));
            lines.push("  (copied to models--<org>--<name>/snapshots/<revision>/ in another Hugging Face cache, with refs/main naming the revision, it's found there)".into());
        }
    }
    lines.join("\n")
}

// ---- in the background: a copy, a build

#[derive(Clone, Debug, PartialEq)]
enum JobKind {
    Copy { model: String, host: String, member: String },
    BuildApple,
}

#[derive(Clone, Debug, PartialEq)]
enum JobState {
    Going,
    Done(String),
    Failed(String),
}

#[derive(Clone, Debug)]
struct Job {
    id: String,
    kind: JobKind,
    state: JobState,
    done: u64,
    total: u64,
    /// A build's last lines.
    log: Vec<String>,
}

/// The copies and builds asked for since this host started, oldest first.
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

fn jobs() -> Vec<Job> {
    JOBS.lock().unwrap().clone()
}

impl Job {
    /// Begun, unless the same is going already (None).
    fn begin(kind: JobKind, total: u64) -> Option<String> {
        let mut jobs = JOBS.lock().unwrap();
        if jobs.iter().any(|j| j.kind == kind && j.state == JobState::Going) {
            return None;
        }
        // (the last of the same is what's told of it now)
        jobs.retain(|j| j.kind != kind);
        let id = uuid::Uuid::new_v4().to_string();
        jobs.push(Job { id: id.clone(), kind, state: JobState::Going, done: 0, total, log: Vec::new() });
        Some(id)
    }

    fn change(id: &str, how: impl FnOnce(&mut Job)) {
        if let Some(job) = JOBS.lock().unwrap().iter_mut().find(|j| j.id == id) {
            how(job);
        }
    }

    fn over(id: &str, end: Result<String, String>) {
        Self::change(id, |j| j.state = end.map_or_else(JobState::Failed, JobState::Done));
        providers::found(false, Duration::ZERO);
    }

    fn line(&self) -> String {
        match &self.kind {
            JobKind::Copy { model, host, .. } => {
                let how = match &self.state {
                    JobState::Going => format!("{} of {}", size(self.done), size(self.total)),
                    JobState::Done(_) => "done".into(),
                    JobState::Failed(why) => format!("failed ({why})"),
                };
                format!("Copying {model} from {host}: {how}")
            }
            JobKind::BuildApple => match &self.state {
                JobState::Going => "Building apple-claude".into(),
                JobState::Done(said) => said.clone(),
                JobState::Failed(why) => format!("apple-claude didn't build: {why}"),
            },
        }
    }

    /// What's told of it once it's over.
    fn told(&self) -> String {
        match (&self.kind, &self.state) {
            (JobKind::Copy { model, host, .. }, JobState::Failed(why)) => format!("Copying {model} from {host} failed: {why}"),
            (_, JobState::Done(said)) => said.clone(),
            _ => self.line(),
        }
    }
}

fn job(id: &str) -> Answer {
    let found = jobs().into_iter().find(|j| j.id == id).ok_or_else(|| Failure::value("there's no such copy or build here"))?;
    let running = found.state == JobState::Going;
    let text = if running { found.line() } else { found.told() };
    Ok(wire::ModelSetupReply { running: Some(Some(running)), ..said(text) })
}

fn background(name: &str, id: String, work: impl FnOnce(&str) -> Result<String, String> + Send + 'static) {
    let held = id.clone();
    let begun = std::thread::Builder::new().name(name.into()).spawn(move || {
        // (any way it ends is said: never left as going)
        let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&id)));
        Job::over(&id, end.unwrap_or_else(|_| Err("it stopped short".into())));
    });
    if let Err(e) = begun {
        Job::over(&held, Err(e.to_string()));
    }
}

fn copy(asked: &wire::ModelSetup) -> Answer {
    let model = one(asked)?;
    let member = modelfiles::member_of(&text(&asked.host)).map_err(Failure::value)?;
    let found = modelfiles::there(&member, &model, kind_of(asked)).map_err(Failure::value)?;
    let (known, total) = match &found {
        Where::Ollama(m) => (m.name.clone(), m.size),
        Where::Mlx(m) => (m.repo.clone(), m.size),
    };
    let kind = JobKind::Copy { model: known.clone(), host: member.name.clone(), member: member.id.clone() };
    let already = || Ok(said(format!("{known} is being copied from {} already: local_models says how it's going.", member.name)));
    if jobs().iter().any(|j| j.kind == kind && j.state == JobState::Going) {
        return already();
    }
    let have = if let Where::Ollama(m) = &found {
        modelfiles::copies(&m.name).map_err(Failure::value)?;
        ollama_models()?
    } else {
        vec![]
    };
    let gb = format!("{:.1}", total as f64 / 1e9);
    let mut with = vec![("model", known.as_str().into()), ("size", gb.into()), ("host", member.name.as_str().into())];
    let key = match &found {
        Where::Mlx(_) => {
            with.push(("hub", models::hf_hub().display().to_string().into()));
            "meta_asks.copy_mlx"
        }
        Where::Ollama(m) if have.iter().any(|(n, _)| *n == m.name) => {
            with.push(("name", m.name.as_str().into()));
            "meta_asks.copy_ollama_replacing"
        }
        Where::Ollama(_) => "meta_asks.copy_ollama",
    };
    if let Some(ask) = unagreed(asked, say_with(key, &with), "common.copy", &(&member.id, &found)) {
        return Ok(ask);
    }
    let Some(id) = Job::begin(kind, total) else {
        return already();
    };
    let (host, name) = (member.name.clone(), known.clone());
    background("copy-model", id.clone(), move |id| {
        let progress = |done: u64| Job::change(id, |j| j.done = done.min(j.total));
        match found {
            Where::Ollama(m) => {
                let here = modelfiles::ollama_fetch(&member.id, &m, &progress)?;
                Ok(format!("Copied {name} from {host}: Ollama has it as {here}."))
            }
            Where::Mlx(m) => {
                let dir = modelfiles::mlx_fetch(&member.id, &m, &progress)?;
                Ok(format!("Copied {name} from {host}: it's in {}, and listed among MLX's models.", dir.display()))
            }
        }
    });
    Ok(wire::ModelSetupReply {
        id: Some(Some(id)),
        ..said(format!("Copying {known} in the background; you're told when it's done (local_models says how it's going)."))
    })
}

// ---- Apple's adapter

/// This macOS's version; empty on anything else.
fn macos() -> String {
    if !cfg!(target_os = "macos") {
        return String::new();
    }
    let out = Command::new("/usr/bin/sw_vers").arg("-productVersion").stdin(Stdio::null()).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

/// Whether a macOS version runs Apple's model.
fn fits(version: &str) -> bool {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= APPLE_NEEDS
}

fn apple_needs() -> String {
    format!("macOS {}.{} or later", APPLE_NEEDS.0, APPLE_NEEDS.1)
}

fn apple_source() -> Option<PathBuf> {
    Some(models::repo().join("apple-claude")).filter(|d| d.join("Package.swift").is_file())
}

fn apple_lines() -> Vec<String> {
    let build = jobs().into_iter().find(|j| j.kind == JobKind::BuildApple);
    let built = models::apple_exe().is_some();
    let state = match build.as_ref().map(|j| &j.state) {
        _ if built => "built",
        Some(JobState::Going) => "building now",
        Some(JobState::Failed(_)) => "its build failed",
        _ => "not built",
    };
    let version = macos();
    let mut line = format!("Apple's on-device model (apple-claude): {state}; macOS {version}");
    if !fits(&version) {
        line += &format!(", it needs {}", apple_needs());
    }
    if !built {
        if models::which("swift").is_none() {
            line += "; no swift (Xcode's command line tools)";
        }
        line += match (&build, apple_source()) {
            (_, None) => "; its source isn't on this machine, so it can't be built here",
            (None, _) => " (build_apple_adapter)",
            _ => "",
        };
    }
    let mut lines = vec![line];
    if let Some(job) = build.filter(|j| !built && matches!(j.state, JobState::Failed(_)) && !j.log.is_empty()) {
        lines.push(format!("  its build's last lines: {}", job.log[job.log.len().saturating_sub(6)..].join(" | ")));
    }
    lines
}

fn build_apple(asked: &wire::ModelSetup) -> Answer {
    if !cfg!(target_os = "macos") {
        return Err(Failure::value("apple-claude runs on macOS only."));
    }
    if let Some(exe) = models::apple_exe() {
        return Ok(said(format!("apple-claude is built already ({}).", exe.display())));
    }
    let version = macos();
    if !fits(&version) {
        return Err(Failure::value(format!("Apple's on-device model needs {}; this is {version}.", apple_needs())));
    }
    let Some(folder) = apple_source() else {
        return Err(Failure::value("apple-claude's source isn't on this machine, so it can't be built here."));
    };
    let Some(swift) = models::which("swift") else {
        return Err(Failure::value(
            "There's no swift here: the user installs Xcode, or its command line tools (xcode-select --install), first.",
        ));
    };
    if let Some(ask) = unagreed(asked, say("meta_asks.build_apple", &[]), "meta_asks.build", &()) {
        return Ok(ask);
    }
    let Some(id) = Job::begin(JobKind::BuildApple, 0) else {
        return Ok(said("It's building already: local_models says how it's going."));
    };
    background("build-apple-claude", id.clone(), move |id| {
        let keep = |line: String| {
            Job::change(id, |j| {
                j.log.push(line);
                let over = j.log.len().saturating_sub(LOG_LINES);
                j.log.drain(..over);
            })
        };
        // (what it says goes to both, in the order it's said)
        let (read, write) = std::io::pipe().map_err(|e| e.to_string())?;
        let mut build = {
            let mut command = Command::new(&swift);
            command.args(["build", "-c", "release"]).current_dir(&folder).stdin(Stdio::null());
            command.stdout(write.try_clone().map_err(|e| e.to_string())?).stderr(write);
            command.spawn().map_err(|e| e.to_string())?
        };
        for line in BufReader::new(read).split(b'\n').map_while(Result::ok) {
            keep(String::from_utf8_lossy(&line).trim_end().to_owned());
        }
        let ended = build.wait().map_err(|e| e.to_string())?;
        if ended.success() && models::apple_exe().is_some() {
            Ok("apple-claude is built: Apple's model is in the pickers.".into())
        } else {
            Err("local_models has its last lines".into())
        }
    });
    Ok(wire::ModelSetupReply { id: Some(Some(id)), ..said("Building apple-claude in the background; you're told when it's done.") })
}

/// What Ollama says as it pulls, a line at a time.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Pulled {
    pub status: Option<String>,
    pub error: Option<String>,
    pub digest: Option<String>,
    pub total: Option<u64>,
    pub completed: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_go_by_ollamas_names_and_a_missing_one_is_said() {
        let have = || vec![("qwen3:latest".to_owned(), 5), ("tiny:1b".to_owned(), 1)];
        let asked = |names: &[&str]| resolved(&names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>(), have());
        assert_eq!(asked(&["qwen3", "qwen3:latest", "tiny:1b"]).unwrap(), have());
        assert_eq!(asked(&["tiny:1b", "gone"]).unwrap_err().0, "Ollama has no gone: it has qwen3:latest, tiny:1b.");
    }

    #[test]
    fn only_what_ollama_says_of_the_model_is_its_fault() {
        for own in ["500: read GGUF metadata: too long", "400: does not support embeddings", "404: model 'x' not found"] {
            assert!(models_fault(own), "{own}");
        }
        for not in [
            "503: server busy", "401: sign in first", "500: model requires more system memory", "Connection reset by peer",
            "timed out", "its answer couldn't be read",
        ] {
            assert!(!models_fault(not), "{not}");
        }
    }

    #[test]
    fn a_macos_too_old_for_apples_model_is_told_apart() {
        assert!(["26.4", "26.5.1", "27.0", "27"].iter().all(|v| fits(v)));
        assert!(["26.3.9", "26", "15.6", ""].iter().all(|v| !fits(v)));
    }

    #[test]
    fn a_job_is_begun_once_and_told_of_when_its_over() {
        let kind = || JobKind::Copy { model: "tiny:1b".into(), host: "Desk".into(), member: "job-test".into() };
        let id = Job::begin(kind(), 2_000_000_000).unwrap();
        assert!(Job::begin(kind(), 2_000_000_000).is_none());
        Job::change(&id, |j| j.done = 500_000_000);
        let now = job(&id).unwrap();
        assert_eq!((now.running, now.said), (Some(Some(true)), Some(Some("Copying tiny:1b from Desk: 500 MB of 2.0 GB".into()))));
        Job::change(&id, |j| j.state = JobState::Failed("it went".into()));
        let over = job(&id).unwrap();
        assert_eq!((over.running, over.said), (Some(Some(false)), Some(Some("Copying tiny:1b from Desk failed: it went".into()))));
        assert!(Job::begin(kind(), 1).is_some_and(|again| again != id));
    }

    #[test]
    fn a_server_needs_a_plain_url_and_asks_before_a_key_or_another_machine() {
        let asked = |url: &str, key_env: Option<&str>| wire::ModelSetup {
            op: wire::ModelSetupOp::Value,
            req: None,
            trace: None,
            what: wire::ModelSetupWhat::AddServer,
            models: None,
            repo: None,
            name: Some(Some("Lab".into())),
            thinking: None,
            url: Some(Some(url.into())),
            key_env: key_env.map(|k| Some(k.to_owned())),
            window: None,
            host: None,
            kind: None,
            id: None,
            agreed: None,
        };
        for bad in ["lab.example/v1", "ftp://lab.example", "http://me:pass@lab.example/v1", "http://lab.example/v1?key=1"] {
            assert!(answer(&asked(bad, None)).is_err(), "{bad}");
        }
        assert!(answer(&asked("http://127.0.0.1:1/v1", Some("NO_SUCH_VARIABLE_HERE"))).is_err());
        let far = answer(&asked("https://lab.example/v1", None)).unwrap();
        assert!(far.ask.flatten().unwrap().contains("lab.example"));
        // (yes to one address isn't yes to another, though the question reads the same)
        let other = wire::ModelSetup { agreed: Some(far.token.flatten()), ..asked("https://lab.example/elsewhere", None) };
        assert!(answer(&other).unwrap().ask.flatten().is_some());
        let key = answer(&asked("http://127.0.0.1:1/v1", Some("$PATH"))).unwrap();
        assert!(key.ask.flatten().unwrap().contains("$PATH"));
        // (this machine's, no key: tried at once, and nothing's there)
        assert!(answer(&asked("http://127.0.0.1:1/v1", None)).unwrap_err().0.ends_with("not added."));
    }
}
