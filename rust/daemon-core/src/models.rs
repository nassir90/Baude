//! What runs a model, as baudelib/models.py says it: Apple's on-device model (apple-claude), the MLX models
//! downloaded here (pi-claude, on mlx-vlm's server), and which program a model's value is run by. Where the models
//! besides Claude's are served: providers.rs.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Instant, SystemTime},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::state::{home, xdg};

/// An MLX model as pi-claude/models.json, settings.json, and scanned folders describe it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct MlxEntry {
    pub value: String,
    pub repo: String,
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub input: Option<Vec<String>>,
    /// Whether it thinks (its truthiness, as models.json and settings.json have said it).
    #[serde(default, deserialize_with = "crate::given::truthy", skip_serializing_if = "std::ops::Not::not")]
    pub thinking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
}

/// A model catalog entry as the daemon lists it across Claude, Codex, Antigravity, Apple, MLX, Ollama, and endpoints.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ModelEntry {
    pub value: String,
    #[serde(rename = "resolvedModel", default, skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
    #[serde(rename = "displayName", default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(rename = "providerName", default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<bool>,
    #[serde(rename = "supportsEffort", default, skip_serializing_if = "Option::is_none")]
    pub supports_effort: Option<bool>,
    #[serde(rename = "supportedEffortLevels", default, skip_serializing_if = "Option::is_none")]
    pub supported_effort_levels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

impl ModelEntry {
    /// A model that thinks, run in pi-claude: its thinking levels.
    pub(crate) fn with_effort(mut self) -> Self {
        self.supports_effort = Some(true);
        self.supported_effort_levels = Some(vec![
            "off".into(),
            "low".into(),
            "medium".into(),
            "high".into(),
        ]);
        self
    }

    pub(crate) fn display_or_value(&self) -> &str {
        self.display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.value)
    }

    /// As Info.models lists non-catalog models: just value and displayName (the schema has each listed model as an
    /// object of any JSON).
    pub(crate) fn listed_pair(&self) -> BTreeMap<String, Value> {
        BTreeMap::from([
            ("value".into(), Value::String(self.value.clone())),
            (
                "displayName".into(),
                Value::String(self.display_or_value().to_owned()),
            ),
        ])
    }
}

/// (beta) Apple's on-device model, run by apple-claude.
pub(crate) fn apple_model() -> ModelEntry {
    ModelEntry {
        value: "apple".into(),
        resolved_model: Some("apple-foundation-model".into()),
        display_name: Some("Apple Foundation Model".into()),
        ..Default::default()
    }
}

pub(crate) const MLX_WINDOW: i64 = 32768;
pub(crate) const AGENT: &str = "agent/";
pub(crate) const SERVED: [&str; 2] = ["ollama/", "openai/"];
const FOUND_AGE_S: u64 = 30;

/// The checkout apple-claude/ and pi-claude/ are in (the host's own).
pub(crate) fn repo() -> PathBuf {
    crate::uiindex::checkout().map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        Path::to_owned,
    )
}

pub(crate) fn executable(path: &Path) -> bool {
    crate::platform::is_executable(path)
}

/// apple-claude: BAUDE_APPLE_CLAUDE, else as `swift build -c release` leaves it; None if not built.
pub(crate) fn apple_exe() -> Option<PathBuf> {
    let exe = env::var_os("BAUDE_APPLE_CLAUDE")
        .filter(|s| !s.is_empty())
        .map_or_else(
            || repo().join("apple-claude/.build/release/apple-claude"),
            PathBuf::from,
        );
    executable(&exe).then_some(exe)
}

/// settings.json (XDG config's baude/).
pub(crate) fn settings_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("baude/settings.json")
}

fn entry(m: &MlxEntry) -> ModelEntry {
    let mut out = ModelEntry {
        value: m.value.clone(),
        resolved_model: Some(m.repo.clone()),
        display_name: m.display_name.clone(),
        input: m.input.clone(),
        ..Default::default()
    };
    if m.thinking {
        out = out.with_effort();
    }
    out
}

/// pi-claude/models.json's MLX models.
fn mlx_own() -> Vec<MlxEntry> {
    #[derive(Default, Deserialize)]
    struct List(#[serde(deserialize_with = "crate::given::each")] Vec<MlxEntry>);
    fs::read(repo().join("pi-claude/models.json"))
        .ok()
        .and_then(|b| crate::given::parse::<List>(&b))
        .unwrap_or_default()
        .0
        .into_iter()
        .filter(|m| !m.value.is_empty() && !m.repo.is_empty())
        .collect()
}

/// settings.json (Baude's Settings, as the apps save them), as far as the host reads it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    #[serde(deserialize_with = "crate::given::every")]
    pub endpoints: Vec<EndpointGiven>,
    #[serde(deserialize_with = "crate::given::string")]
    pub ollama_url: Option<String>,
    #[serde(deserialize_with = "crate::given::each")]
    pub mlx_models: Vec<MlxEntry>,
    #[serde(deserialize_with = "crate::given::every")]
    pub mlx_dirs: Vec<crate::given::Scalar>,
    #[serde(deserialize_with = "crate::given::only_true")]
    pub auto_update: bool,
}

/// An OpenAI-compatible endpoint as settings.json gives it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct EndpointGiven {
    #[serde(deserialize_with = "crate::given::string")]
    pub id: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub url: Option<String>,
    pub name: Option<crate::given::Scalar>,
    #[serde(deserialize_with = "crate::given::string")]
    pub key: Option<String>,
    #[serde(deserialize_with = "crate::given::whole")]
    pub window: Option<i64>,
}

/// settings.json as the host reads it (nothing for one that isn't there or isn't one).
pub(crate) fn settings() -> Settings {
    std::fs::read(settings_path()).ok().and_then(|b| crate::given::parse(&b)).unwrap_or_default()
}

/// The MLX models settings.json adds (mlx_models), named as models.json's are.
pub(crate) fn mlx_added() -> Vec<MlxEntry> {
    let own: BTreeSet<String> = mlx_own().into_iter().map(|m| m.value).collect();
    let st = settings();
    st.mlx_models
        .into_iter()
        .filter_map(|mut m| {
            let name = m.display_name.as_deref()?;
            if m.value.is_empty() || own.contains(&m.value) || m.repo.is_empty() {
                return None;
            }
            let short = name.strip_suffix(" (MLX)").unwrap_or(name);
            m.display_name = Some(if short.is_empty() { name } else { short }.to_owned());
            if m.input.is_none() {
                m.input = Some(vec!["text".into()]);
            }
            Some(m)
        })
        .collect()
}

/// Every MLX model pi-claude knows, as models.json has them: its own, settings.json's, then those found.
pub(crate) fn mlx_list() -> Vec<MlxEntry> {
    let mut named = mlx_own();
    named.extend(mlx_added());
    let repos: BTreeSet<String> = named.iter().map(|m| m.repo.clone()).collect();
    let values: BTreeSet<String> = named.iter().map(|m| m.value.clone()).collect();
    named.extend(mlx_found(&repos, values));
    named
}

pub(crate) fn mlx_models() -> Vec<ModelEntry> {
    mlx_list().iter().map(entry).collect()
}

/// Where huggingface_hub keeps what it downloads.
pub(crate) fn hf_hub() -> PathBuf {
    if let Some(p) = env::var_os("HF_HUB_CACHE").filter(|s| !s.is_empty()) {
        return PathBuf::from(p);
    }
    env::var_os("HF_HOME")
        .filter(|s| !s.is_empty())
        .map_or_else(
            || xdg("XDG_CACHE_HOME", ".cache").join("huggingface"),
            PathBuf::from,
        )
        .join("hub")
}

fn expanduser(p: &str) -> PathBuf {
    crate::state::expand(p)
}

/// The folders besides the Hugging Face cache where MLX models are looked for.
pub(crate) fn mlx_dirs() -> Vec<PathBuf> {
    let st = settings();
    let mut out = vec![
        env::var("LMSTUDIO_MODELS_DIR")
            .map(PathBuf::from)
            .unwrap_or_default(),
        home().join(".lmstudio/models"),
        home().join(".cache/lm-studio/models"),
    ];
    out.extend(
        st.mlx_dirs
            .iter()
            .filter_map(|d| match d {
                crate::given::Scalar::Text(d) if !d.trim().is_empty() => Some(expanduser(d)),
                _ => None,
            }),
    );
    let mut seen = BTreeSet::new();
    out.into_iter()
        .filter(|d| !d.as_os_str().is_empty() && d.is_dir())
        .filter(|d| seen.insert(fs::canonicalize(d).unwrap_or_else(|_| d.clone())))
        .collect()
}

fn names(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut out: Vec<String> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    Ok(out)
}

fn talks(snap: &Path) -> bool {
    if names(snap)
        .unwrap_or_default()
        .iter()
        .any(|n| n.starts_with("chat_template."))
    {
        return true;
    }
    /// A tokenizer's config, as far as it says whether the model takes chats.
    #[derive(Default, Deserialize)]
    struct Tokenizer {
        #[serde(default, deserialize_with = "crate::given::truthy")]
        chat_template: bool,
    }
    fs::read(snap.join("tokenizer_config.json")).ok().and_then(|b| crate::given::parse::<Tokenizer>(&b)).is_some_and(|k| k.chat_template)
}

/// A model's folder as MLX loads it, if it's one to talk to with its weights there in full: (size, vision).
fn mlx_folder(snap: &Path) -> Option<(u64, bool)> {
    /// A model's config.json, as far as what it is is read from it: whether it sees.
    #[derive(Deserialize)]
    struct Config {
        #[serde(default)]
        vision_config: Option<serde::de::IgnoredAny>,
    }
    let config: Config = fs::read(snap.join("config.json")).ok().and_then(|b| crate::given::parse(&b))?;
    if !talks(snap) {
        return None;
    }
    let weights: Vec<String> = names(snap)
        .ok()?
        .into_iter()
        .filter(|n| n.ends_with(".safetensors") && snap.join(n).exists())
        .collect();
    /// The safetensors index: which file has each weight.
    #[derive(Default, Deserialize)]
    struct Index {
        #[serde(default, deserialize_with = "crate::given::lenient")]
        weight_map: BTreeMap<String, crate::given::Scalar>,
    }
    let shards: BTreeSet<String> = fs::read(snap.join("model.safetensors.index.json"))
        .ok()
        .and_then(|b| crate::given::parse::<Index>(&b))
        .unwrap_or_default()
        .weight_map
        .into_values()
        .filter_map(|v| if let crate::given::Scalar::Text(t) = v { Some(t) } else { None })
        .collect();
    let have: BTreeSet<String> = weights.iter().cloned().collect();
    if have.is_empty() || !shards.is_subset(&have) {
        return None;
    }
    let size = weights
        .iter()
        .map(|w| fs::metadata(snap.join(w)).map_or(0, |m| m.len()))
        .sum();
    Some((size, config.vision_config.is_some()))
}

/// The snapshot of a repo's folder in the Hugging Face cache that refs/main names, else the newest.
pub(crate) fn hub_snapshot(path: &Path) -> Option<PathBuf> {
    let snap = match fs::read_to_string(path.join("refs/main")) {
        Ok(s) => Some(path.join("snapshots").join(s.trim())),
        Err(_) => fs::read_dir(path.join("snapshots"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .max_by_key(|p| {
                fs::metadata(p)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH)
            }),
    };
    snap.filter(|s| s.is_dir())
}

#[derive(Clone)]
pub(crate) struct Downloaded {
    pub repo: String,
    pub name: String,
    pub size: u64,
    pub vision: bool,
    pub place: &'static str,
}

fn scan_downloaded() -> Vec<Downloaded> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut one = |repo: String, snap: &Path, place: &'static str, out: &mut Vec<Downloaded>| {
        let Some((size, vision)) = mlx_folder(snap) else {
            return;
        };
        let real = fs::canonicalize(snap).unwrap_or_else(|_| snap.to_owned());
        if seen.insert(real) {
            let name = repo
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_owned();
            out.push(Downloaded {
                repo,
                name,
                size,
                vision,
                place,
            });
        }
    };
    let hub =
        |root: &Path,
         out: &mut Vec<Downloaded>,
         one: &mut dyn FnMut(String, &Path, &'static str, &mut Vec<Downloaded>)| {
            for d in names(root).unwrap_or_default() {
                if let Some(rest) = d.strip_prefix("models--").filter(|r| r.contains("--"))
                    && let Some(snap) = hub_snapshot(&root.join(&d))
                {
                    one(rest.replacen("--", "/", 1), &snap, "Hugging Face", out);
                }
            }
        };
    hub(&hf_hub(), &mut out, &mut one);
    let lm: BTreeSet<PathBuf> = [".lmstudio/models", ".cache/lm-studio/models"]
        .iter()
        .map(|d| {
            let p = home().join(d);
            fs::canonicalize(&p).unwrap_or(p)
        })
        .collect();
    for root in mlx_dirs() {
        let real = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let place = if lm.contains(&real)
            || root
                .to_string_lossy()
                .to_lowercase()
                .replace('-', "")
                .contains("lmstudio")
        {
            "LM Studio"
        } else {
            "folder"
        };
        let mut todo = std::collections::VecDeque::from([(root, 0)]);
        while let Some((d, depth)) = todo.pop_front() {
            let Ok(ns) = names(&d) else { continue };
            if d.file_name().is_some_and(|n| n == "hub")
                || ns.iter().any(|n| n.starts_with("models--"))
            {
                hub(&d, &mut out, &mut one);
                continue;
            }
            if d.join("config.json").is_file() {
                one(d.to_string_lossy().into_owned(), &d, place, &mut out);
                continue;
            }
            if depth < 2 {
                todo.extend(
                    ns.iter()
                        .filter(|n| !n.starts_with('.') && d.join(n).is_dir())
                        .map(|n| (d.join(n), depth + 1)),
                );
            }
        }
    }
    out
}

type FoundKey = Vec<(PathBuf, Option<SystemTime>)>;
static FOUND: Mutex<Option<(FoundKey, Instant, Vec<Downloaded>)>> = Mutex::new(None);

/// scan_downloaded's list, scanned again once a folder it looks in has changed, or FOUND_AGE_S on.
pub(crate) fn downloaded() -> Vec<Downloaded> {
    let key: FoundKey = std::iter::once(hf_hub())
        .chain(mlx_dirs())
        .map(|d| {
            let at = fs::metadata(&d).and_then(|m| m.modified()).ok();
            (d, at)
        })
        .collect();
    let mut found = FOUND.lock().unwrap();
    let stale = found
        .as_ref()
        .is_none_or(|(k, at, _)| *k != key || at.elapsed().as_secs() > FOUND_AGE_S);
    if stale {
        *found = Some((key, Instant::now(), scan_downloaded()));
    }
    found.as_ref().unwrap().2.clone()
}

fn slug(s: &str) -> String {
    let re = regex::Regex::new(r"[^a-z0-9.]+").unwrap();
    format!(
        "mlx-{}",
        re.replace_all(&s.to_lowercase(), "-").trim_matches('-')
    )
}

/// The MLX models downloaded here that models.json and settings.json don't name, as models.json would have them.
fn mlx_found(named: &BTreeSet<String>, mut taken: BTreeSet<String>) -> Vec<MlxEntry> {
    let mut all = downloaded();
    all.sort_by_key(|m| m.place != "Hugging Face");
    let mut out = Vec::new();
    for m in all {
        if named.contains(&m.repo) {
            continue;
        }
        let mut value = slug(&m.name);
        if taken.contains(&value) {
            value = slug(&format!("{} {}", m.name, m.place));
        }
        if taken.contains(&value) {
            continue;
        }
        taken.insert(value.clone());
        out.push(MlxEntry {
            value,
            repo: m.repo,
            display_name: Some(m.name),
            input: Some(if m.vision {
                vec!["text".into(), "image".into()]
            } else {
                vec!["text".into()]
            }),
            thinking: false,
            found: Some(m.place.to_owned()),
        });
    }
    out
}

/// Whether an MLX model's weights are here: its folder (a path), or its repo in the Hugging Face cache.
pub(crate) fn is_downloaded(repo: &str) -> bool {
    let path = expanduser(repo);
    if path.is_absolute() {
        return path.is_dir();
    }
    hf_hub()
        .join(format!("models--{}", repo.replace('/', "--")))
        .is_dir()
}

/// pi-claude: BAUDE_PI_CLAUDE, else the `pi-claude` built beside this executable, else the checkout's old script
/// (pi-claude/pi-claude) while it's there.
pub(crate) fn pi_exe() -> PathBuf {
    if let Some(p) = env::var_os("BAUDE_PI_CLAUDE").filter(|s| !s.is_empty()) {
        return PathBuf::from(p);
    }
    let beside = crate::state::own_exe()
        .parent()
        .map(|d| d.join("pi-claude"))
        .filter(|p| executable(p));
    beside.unwrap_or_else(|| repo().join("pi-claude/pi-claude"))
}

/// Where pi is installed and pi-claude keeps its logs, MLX server's keeper and sessions.
pub(crate) fn pi_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("baude/pi")
}

pub(crate) fn pi_path() -> PathBuf {
    env::var_os("BAUDE_PI")
        .filter(|s| !s.is_empty())
        .map_or_else(|| pi_dir().join("node_modules/.bin/pi"), PathBuf::from)
}

pub(crate) fn pi_installed() -> bool {
    executable(&pi_path())
}

/// Where pi-claude keeps MLX's server, behind its gate.
pub(crate) fn mlx_port() -> u16 {
    env::var("BAUDE_MLX_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .filter(|p| *p != 0)
        .unwrap_or(48151)
}

fn which(name: &str) -> Option<PathBuf> {
    which::which(name).ok()
}

/// mlx-vlm's server, which pi-claude serves MLX models with; None if it isn't installed.
pub(crate) fn mlx_server() -> Option<PathBuf> {
    let exe = which("mlx_vlm.server").unwrap_or_else(|| home().join(".local/bin/mlx_vlm.server"));
    executable(&exe).then_some(exe)
}

/// What MLX's models need here and haven't, each with how it's put right: [] when they run.
pub(crate) fn mlx_missing() -> Vec<String> {
    use crate::wording::{say, say_with};
    let mut out = Vec::new();
    if !pi_installed() {
        let pi = pi_path();
        let folder = pi
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .unwrap_or(Path::new(""));
        out.push(say_with(
            "model_providers.pi_missing",
            &[("folder", folder.to_string_lossy().into())],
        ));
    }
    if mlx_server().is_none() {
        let lm = which("mlx_lm.server").is_some()
            || executable(&home().join(".local/bin/mlx_lm.server"));
        out.push(say(
            if lm {
                "model_providers.mlx_vlm_missing_lm"
            } else {
                "model_providers.mlx_vlm_missing"
            },
            &[],
        ));
    }
    out
}

/// mlx_models whose weights are here.
pub(crate) fn downloaded_models() -> Vec<ModelEntry> {
    mlx_models()
        .into_iter()
        .filter(|m| m.resolved_model.as_deref().is_some_and(is_downloaded))
        .collect()
}

/// (the member of the mesh, its value there) of a model run on another host as an agent.
pub(crate) fn proxied(model: Option<&str>) -> Option<(String, String)> {
    let rest = model?.strip_prefix(AGENT)?;
    let (member, inner) = rest.split_once('/').unwrap_or((rest, ""));
    (!member.is_empty() && !inner.is_empty()).then(|| (member.to_owned(), inner.to_owned()))
}

/// The program a model runs on (sessions::program), an MLX model in this machine's folder pi's too.
pub(crate) fn model_program(model: Option<&str>) -> &'static str {
    match crate::sessions::program(model) {
        "claude" if model.is_some_and(|v| mlx_models().iter().any(|m| m.value == v)) => "pi",
        program => program,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs() {
        assert_eq!(model_program(Some("opus")), "claude");
        assert_eq!(model_program(Some("apple")), "apple");
        assert_eq!(model_program(Some("ollama/qwen3:4b")), "pi");
        assert_eq!(model_program(Some("mlx-qwen")), "pi");
        assert_eq!(model_program(Some("agent/abc/apple")), "apple");
        assert_eq!(model_program(Some("codex/default")), "codex");
        assert_eq!(slug("Qwen3 4B_MLX"), "mlx-qwen3-4b-mlx");
        assert_eq!(
            proxied(Some("agent/m/x/y")),
            Some(("m".into(), "x/y".into()))
        );
    }
}

/// Might Claude's fast mode be on for model (an Opus, or the CLI's default, which is one), so its claude is started
/// with it: the CLI's own supportsFastMode says for sure, as the window's toggle shows it (BaudeInternal#440).
pub(crate) fn fast_capable(model: Option<&str>) -> bool {
    let m = model.filter(|m| !m.is_empty()).map_or_else(|| "default".to_owned(), str::to_lowercase);
    crate::sessions::program(model) == "claude" && (m == "default" || m.contains("opus"))
}
