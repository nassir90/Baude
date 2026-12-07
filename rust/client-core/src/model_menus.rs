//! The chat header's model picker, provider picker, Effort and Mode menus, and the status bar under the composer
//! (pickers.ModelPicker, windowdrafts.sync_models / sync_providers / sync_effort_choices / sync_mode / mode_refused,
//! baudelib.providers, windowproc.update_status / cost_said / sync_dots, chatparts.ContextUsage).
//!
//! The model picker lists every model in the mesh once (Claude's as claude lists them, then every provider's, the
//! chat's host's first, one of each kind however many hosts have it), named by one formatter (`model_name`: as its host
//! lists it, else as its id reads by families.json's names, else its name to what serves it), its slug on hover only,
//! grouped under its family (its program's first: Antigravity's under Antigravity, Codex under GPT). The provider
//! picker lists where the chat's model runs.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

use regex::Regex;
use serde_json::{Value, json};

use crate::{chat::fmt_tokens, copy::say};

const AGENT: &str = "agent/";
const DEFAULTS: [&str; 3] = ["default", "codex/default", "antigravity/default"];
const ALIASES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];

/// families.json: (icon key, heading name, pattern, [(id pattern, as)]), and its programs (program, icon, copy key).
struct Families {
    families: Vec<(String, String, Regex, Vec<(Regex, String)>)>,
    programs: Vec<(String, String, String)>,
}

fn families() -> &'static Families {
    static FAMILIES: OnceLock<Families> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let doc: Value =
            serde_json::from_str(include_str!("../../../schema/icons/models/families.json"))
                .expect("families.json is JSON");
        let families = doc["families"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let names = f["names"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|n| {
                        Some((
                            Regex::new(&format!("(?i)^(?:{})$", n["match"].as_str()?)).ok()?,
                            n["as"].as_str()?.to_owned(),
                        ))
                    })
                    .collect();
                Some((
                    f["icon"].as_str()?.to_owned(),
                    f["name"].as_str()?.to_owned(),
                    Regex::new(&format!("(?i){}", f["match"].as_str()?)).ok()?,
                    names,
                ))
            })
            .collect();
        let programs = doc["programs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some((
                    p["program"].as_str()?.to_owned(),
                    p["icon"].as_str()?.to_owned(),
                    p["copy"].as_str()?.to_owned(),
                ))
            })
            .collect();
        Families { families, programs }
    })
}

/// (the member of the mesh, its value there) of a model run on another host as an agent (agent/<member>/<value>).
pub fn proxied(value: &str) -> Option<(&str, &str)> {
    let rest = value.strip_prefix(AGENT)?;
    let (member, inner) = rest.split_once('/')?;
    (!member.is_empty() && !inner.is_empty()).then_some((member, inner))
}

/// The program a model runs on (models.model_program): claude, codex, antigravity, apple or pi.
pub fn program(value: &str) -> &'static str {
    if ALIASES.contains(&value) || value.starts_with("claude-") {
        return "claude";
    }
    if let Some((_, inner)) = proxied(value) {
        return if inner == "apple" { "apple" } else { "pi" };
    }
    if value.starts_with("codex/") {
        "codex"
    } else if value.starts_with("antigravity/") {
        "antigravity"
    } else if value == "apple" {
        "apple"
    } else if value.starts_with("ollama/")
        || value.starts_with("openai/")
        || value.starts_with("mlx-")
    {
        "pi"
    } else {
        "claude"
    }
}

/// A model's provider by its value (providers.provider_of): "apple", "mlx", "ollama", "openai/<id>",
/// "agent/<member>/<apple|mlx>"; None for Claude's (and Codex's, Antigravity's).
pub fn provider_of(model: &Value) -> Option<String> {
    if let Some(p) = model["provider"].as_str() {
        return Some(p.to_owned());
    }
    let value = model["value"].as_str()?;
    if let Some((member, inner)) = proxied(value) {
        return Some(format!(
            "{AGENT}{member}/{}",
            if inner == "apple" { "apple" } else { "mlx" }
        ));
    }
    if value == "apple" {
        Some("apple".into())
    } else if value.starts_with("mlx-") {
        Some("mlx".into())
    } else if value.starts_with("ollama/") {
        Some("ollama".into())
    } else if value.starts_with("openai/") && value.matches('/').count() >= 2 {
        Some(format!("openai/{}", value.split('/').nth(1).unwrap()))
    } else {
        None
    }
}

/// Whether a provider is a runtime its models are served by (MLX's, Ollama, an endpoint), not Apple's on-device model,
/// which macOS runs as claude runs Claude's (providers.has_runtime).
fn has_runtime(pid: Option<&str>) -> bool {
    pid.is_some_and(|p| p != "apple" && !(p.starts_with(AGENT) && p.ends_with("/apple")))
}

/// A provider as it's shown: Ollama, MLX, Apple, an endpoint's id.
pub fn provider_name(pid: &str) -> String {
    match pid {
        "apple" => "Apple".into(),
        "mlx" => "MLX".into(),
        "ollama" => "Ollama".into(),
        _ => pid.strip_prefix("openai/").unwrap_or(pid).to_owned(),
    }
}

/// A model run on your own machines, which costs nothing a token (providers.runs_free).
pub fn runs_free(value: &str) -> bool {
    match provider_of(&json!({"value": value})) {
        Some(p) if ["apple", "mlx", "ollama"].contains(&p.as_str()) || p.starts_with(AGENT) => true,
        Some(p) => {
            static MESH: OnceLock<Regex> = OnceLock::new();
            MESH.get_or_init(|| {
                Regex::new(r"^openai/mesh-[a-z0-9]{1,8}-(ollama|mlx|apple)$").unwrap()
            })
            .is_match(&p)
        }
        None => false,
    }
}

/// A model's id as it reads as a name where no host lists it (models.id_name, families.json's names): claude-opus-4-7
/// is "Opus 4.7".
pub fn id_name(value: &str) -> Option<String> {
    for (_, _, _, names) in &families().families {
        for (pattern, said) in names {
            if let Some(hit) = pattern.captures(value) {
                static PART: OnceLock<Regex> = OnceLock::new();
                let part = PART.get_or_init(|| Regex::new(r"\{(\d+)\}").unwrap());
                return Some(
                    part.replace_all(said, |g: &regex::Captures| {
                        let n: usize = g[1].parse().unwrap_or(0);
                        let text = hit
                            .get(n)
                            .map_or("", |m| m.as_str())
                            .replace(['-', '_'], " ");
                        let mut chars = text.chars();
                        chars
                            .next()
                            .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                            .unwrap_or_default()
                    })
                    .into_owned(),
                );
            }
        }
    }
    None
}

/// A Claude model's name as compared (models._folded): "Opus 5.5", "claude-opus-5-5" and its dated snapshot are one.
fn folded(name: &str) -> Option<String> {
    static BRACKETS: OnceLock<Regex> = OnceLock::new();
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    static SUFFIX: OnceLock<Regex> = OnceLock::new();
    let s = name.to_lowercase();
    let s = BRACKETS
        .get_or_init(|| Regex::new(r"\[[^\]]*\]|\([^)]*\)").unwrap())
        .replace_all(&s, " ");
    let s = PREFIX
        .get_or_init(|| Regex::new(r"^(?:[a-z]+\.)?(?:anthropic[./])?claude[-_ ]?").unwrap())
        .replace(s.trim(), "");
    let s = SUFFIX
        .get_or_init(|| Regex::new(r"(?:-v\d+(?::\d+)?$)|(?:[-_@ ]\d{8}$)").unwrap())
        .replace_all(s.trim(), "");
    let s: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    (!s.is_empty()).then_some(s)
}

/// The names a Claude model goes by, as compared (models.claude_names): its value, what it resolves to, its name, and
/// the name its description starts with; a 1M-context one's all end "[1m]".
fn claude_names(m: &Value) -> BTreeSet<String> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static LONG: OnceLock<Regex> = OnceLock::new();
    let head = m["description"]
        .as_str()
        .map(|d| d.split('·').next().unwrap_or("").trim().to_lowercase())
        .filter(|h| {
            HEAD.get_or_init(|| Regex::new(r"^[a-z]+ \d+(?:\.\d+)*(?: \(1m context\))?$").unwrap())
                .is_match(h)
        });
    let said: Vec<String> = [
        m["value"].as_str().map(str::to_owned),
        m["resolvedModel"].as_str().map(str::to_owned),
        m["displayName"].as_str().map(str::to_owned),
        head,
    ]
    .into_iter()
    .flatten()
    .collect();
    let long = LONG.get_or_init(|| Regex::new(r"\[1m\]|\b1m\b").unwrap());
    let tag = if said.iter().any(|s| long.is_match(&s.to_lowercase())) {
        "[1m]"
    } else {
        ""
    };
    said.iter()
        .filter_map(|s| folded(s))
        .map(|f| f + tag)
        .collect()
}

/// The row of Claude's listed a model said another way is (models.claude_match): its own, else the first going by
/// one of its names (claude-opus-5-5 is "Opus 5.5"), so a chat's model recorded as an id ticks Claude's row for it.
pub fn claude_match<'a>(value: &str, listed: &'a [Value]) -> Option<&'a Value> {
    if let Some(hit) = listed.iter().find(|m| m["value"] == value) {
        return Some(hit);
    }
    if program(value) != "claude" {
        return None;
    }
    let names = claude_names(&json!({"value": value}));
    listed.iter().find(|m| !claude_names(m).is_disjoint(&names))
}

/// A model's name, the same everywhere (providers.model_name): as listed, by its value or what it resolves to, or
/// Claude's row it is; else as its id reads; else its name to what serves it.
pub fn model_name(value: &str, listed: &[Value]) -> String {
    let models: Vec<Value> = listed
        .iter()
        .filter(|m| m["value"].as_str().is_some_and(|v| !DEFAULTS.contains(&v)))
        .cloned()
        .collect();
    let claude: Vec<Value> = models
        .iter()
        .filter(|m| {
            let v = m["value"].as_str().unwrap_or("");
            provider_of(m).is_none() && !v.starts_with("codex/") && !v.starts_with("antigravity/")
        })
        .cloned()
        .collect();
    let hit = listed
        .iter()
        .find(|m| m["value"] == value)
        .or_else(|| models.iter().find(|m| m["resolvedModel"] == value))
        .or_else(|| claude_match(value, &claude));
    if let Some(name) = hit.and_then(|m| m["displayName"].as_str()) {
        return name.to_owned();
    }
    if let Some((_, inner)) = proxied(value) {
        return model_name(inner, listed);
    }
    if let Some(rest) = value.strip_prefix("ollama/") {
        return rest.to_owned();
    }
    if value.starts_with("openai/") && value.matches('/').count() >= 2 {
        return value.splitn(3, '/').nth(2).unwrap().to_owned();
    }
    id_name(value).unwrap_or_else(|| value.to_owned())
}

/// A model's slug, shown on hover only (providers.model_slug): what its server or claude calls it.
pub fn model_slug(value: &str, listed: &[Value]) -> String {
    listed
        .iter()
        .find(|m| m["value"] == value)
        .and_then(|m| m["resolvedModel"].as_str().or(m["id"].as_str()))
        .filter(|s| !s.is_empty())
        .unwrap_or(value)
        .to_owned()
}

/// (icon key, heading) of a model's family (pickers.model_family): its program's (Antigravity's), else by a word of its
/// name, else by its value's last part; (None, "Other").
pub fn family(value: &str, label: &str) -> (Option<&'static str>, String) {
    let all = families();
    if let Some((_, icon, copy)) = all.programs.iter().find(|(p, _, _)| p == program(value)) {
        return (Some(icon.as_str()), say(copy, &[]));
    }
    let label = label.to_lowercase();
    let last = value
        .to_lowercase()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned();
    let words: Vec<&str> = label.split_whitespace().collect();
    for said in [words, vec![last.as_str()]] {
        if let Some((icon, name, _, _)) = all
            .families
            .iter()
            .find(|(_, _, re, _)| said.iter().any(|s| re.is_match(s)))
        {
            return (Some(icon.as_str()), name.clone());
        }
    }
    (None, say("common.other", &[]))
}

/// The icon drawn beside a model: baude-model-<family>-symbolic.
pub fn icon(value: &str, label: &str) -> Option<String> {
    family(value, label)
        .0
        .map(|key| format!("baude-model-{key}-symbolic"))
}

/// What a model's served as, any case: its repo or its name to its server (providers.kind); None for Apple's.
fn kind(m: &Value) -> Option<String> {
    if !has_runtime(provider_of(m).as_deref()) {
        return None;
    }
    m["resolvedModel"]
        .as_str()
        .or(m["id"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

/// Whether two models are the same one on two hosts (providers.same).
fn same(a: &Value, b: &Value) -> bool {
    match (kind(a), kind(b)) {
        (Some(ka), Some(kb)) if ka != kb => return false,
        (Some(_), Some(_)) => {}
        _ => {
            let name = |m: &Value| {
                m["displayName"]
                    .as_str()
                    .or(m["value"].as_str())
                    .unwrap_or("")
                    .to_lowercase()
            };
            if name(a) != name(b) {
                return false;
            }
        }
    }
    let differ = |k: &str| !a[k].is_null() && !b[k].is_null() && a[k] != b[k];
    !(differ("version")
        || differ("digest")
        || differ("window") && a["digest"].is_null() && b["digest"].is_null())
}

/// Models as one of each: (the one listed, every one the same), in order; the one listed is first's where it's one.
fn alike(models: &[Value], first: Option<&str>) -> Vec<(Value, Vec<Value>)> {
    let mut groups: Vec<Vec<Value>> = Vec::new();
    for m in models {
        match groups.iter_mut().find(|g| g.iter().all(|x| same(m, x))) {
            Some(g) => g.push(m.clone()),
            None => groups.push(vec![m.clone()]),
        }
    }
    groups
        .into_iter()
        .map(|g| {
            let lead = first
                .and_then(|v| g.iter().find(|m| m["value"] == v))
                .unwrap_or(&g[0])
                .clone();
            (lead, g)
        })
        .collect()
}

/// A model's name with what tells it from another of the same name: its window or version where they differ, else its
/// digest (providers.told_apart): "qwen3:8b (16k)", "Apple Foundation Model (v3)".
fn told_apart(m: &Value, listed: &[Value]) -> String {
    let name_of = |x: &Value| {
        x["displayName"]
            .as_str()
            .or(x["value"].as_str())
            .unwrap_or("")
            .to_owned()
    };
    let name = name_of(m);
    let named: Vec<&Value> = listed
        .iter()
        .filter(|x| name_of(x).to_lowercase() == name.to_lowercase())
        .collect();
    if named.len() < 2 {
        return name;
    }
    let others: Vec<&&Value> = named.iter().filter(|x| ***x != *m).collect();
    let differs = |k: &str| others.iter().any(|x| x[k] != m[k]);
    let (window, version) = (differs("window"), differs("version"));
    let mut tags = Vec::new();
    if window && let Some(w) = m["window"].as_u64() {
        tags.push(format!("{}k", w / 1024));
    }
    if version && let Some(v) = m["version"].as_str().filter(|v| !v.is_empty()) {
        tags.push(format!("v{v}"));
    }
    if !window
        && !version
        && let Some(d) = m["digest"].as_str()
    {
        tags.push(d.trim_start_matches("sha256:").chars().take(7).collect());
    }
    if tags.is_empty() {
        name
    } else {
        format!("{name} ({})", tags.join(", "))
    }
}

/// The id another member's provider has here as an endpoint (mesh.endpoint_id).
pub fn endpoint_id(member: &str, provider: &str) -> String {
    let mut slug: String = provider
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if slug.chars().count() > 17 {
        use sha1::Digest;
        let hash = sha1::Sha1::digest(provider.as_bytes());
        let hex: String = hash.iter().take(3).map(|b| format!("{b:02x}")).collect();
        slug = format!("{}-{hex}", slug.chars().take(10).collect::<String>());
    }
    let member: String = member
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    format!("mesh-{member}-{slug}")
}

/// Another host's provider's models as a chat here runs them (providers.elsewhere): through the mesh's proxy where it
/// serves HTTP (openai/<endpoint>/<id>), else as an agent there (agent/<member>/<value>).
pub fn elsewhere(p: &Value, member: &str) -> (String, Vec<Value>) {
    let keep = [
        "id", "tools", "window", "version", "digest", "input", "thinking",
    ];
    let pid_raw = p["id"].as_str().unwrap_or("");
    let http = p["http"] == true;
    let pid = if http {
        format!("openai/{}", endpoint_id(member, pid_raw))
    } else {
        format!("{AGENT}{member}/{pid_raw}")
    };
    let models = p["models"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let raw = m["value"].as_str().unwrap_or("");
            let value = if http {
                format!("{pid}/{}", m["id"].as_str().unwrap_or(raw))
            } else {
                format!("{AGENT}{member}/{raw}")
            };
            let mut out = json!({"value": value, "provider": pid,
                "displayName": m["displayName"].as_str().unwrap_or(raw)});
            for k in keep {
                if !m[k].is_null() {
                    out[k] = m[k].clone();
                }
            }
            if m["id"].is_null()
                && let Some(r) = m["resolvedModel"].as_str()
            {
                out["id"] = json!(r);
            }
            if http && m["thinking"] == true {
                out["supportsEffort"] = json!(true);
                out["supportedEffortLevels"] = json!(["off", "low", "medium", "high"]);
            }
            out
        })
        .collect();
    (pid, models)
}

/// One provider's models, as the provider picker groups them: (key "host|pid", host's name, provider's name, models).
pub type ProviderModels = (String, String, String, Vec<Value>);

/// Models by provider (providers.group): Claude's and Apple's left out, Apple's, MLX, Ollama, then endpoints.
pub fn group(models: &[Value]) -> Vec<(String, String, Vec<Value>)> {
    let mut out: BTreeMap<(usize, String), (String, String, Vec<Value>)> = BTreeMap::new();
    for m in models {
        if m["value"].as_str().is_none_or(str::is_empty) {
            continue;
        }
        let pid = provider_of(m);
        if !has_runtime(pid.as_deref()) {
            continue;
        }
        let pid = pid.unwrap();
        let rank = ["apple", "mlx", "ollama"]
            .iter()
            .position(|p| *p == pid)
            .unwrap_or(3);
        let name = m["providerName"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| provider_name(&pid));
        out.entry((rank, pid.clone()))
            .or_insert_with(|| (pid, name, vec![]))
            .2
            .push(m.clone());
    }
    out.into_values().collect()
}

/// A member of the mesh as the provider picker has it: its id, its name, whether it's this machine, its providers.
#[derive(Clone, Debug)]
pub struct MeshHost {
    pub id: String,
    pub name: String,
    pub here: bool,
    pub providers: Vec<Value>,
}

/// What the header's pickers are built from (sync_models, sync_providers).
#[derive(Default)]
pub struct MenuInput<'a> {
    /// The chat's agent's initialize models (else as its host last heard them).
    pub claude: &'a [Value],
    /// Every model the chat's host can run, as it lists them (Codex's catalogue among them).
    pub host_models: &'a [Value],
    /// The chat's host: its id (the mesh's), its name.
    pub host_id: Option<&'a str>,
    pub host_name: &'a str,
    /// The mesh's members and their providers (this machine's first).
    pub mesh: &'a [MeshHost],
    /// The chat's model (None: claude's own default).
    pub model: Option<&'a str>,
    /// One picked mid-turn, waiting for its end.
    pub pending: Option<&'a str>,
}

/// A row of the model picker.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRow {
    pub value: String,
    pub name: String,
    /// Its slug, the name's tooltip.
    pub slug: String,
    pub icon: Option<String>,
    /// Its family's heading, shown over the first row of each family.
    pub family: String,
    /// What a search looks in: its value, its name, its family's.
    pub haystack: String,
}

/// The header's model and provider pickers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelMenu {
    /// In order, one family's rows together, families in the order their first model was given.
    pub rows: Vec<ModelRow>,
    /// The row picked (its value).
    pub pick: Option<String>,
    /// The provider picker: each host's providers that have the chat's model (key, its name), on picked's.
    pub providers: Vec<(String, Vec<(String, String)>)>,
    pub provider_pick: Option<String>,
    /// Each provider's copy of the chat's model (key → value): picking one moves the chat there.
    pub alike: BTreeMap<String, String>,
    /// Every model's info as listed (effort levels, fast mode, window).
    pub info: BTreeMap<String, Value>,
}

impl ModelMenu {
    pub fn build(input: &MenuInput) -> Self {
        // (models_info: claude's own, the host's list, the default alias's)
        let mut info: BTreeMap<String, Value> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();
        let mut put = |m: &Value, info: &mut BTreeMap<String, Value>| {
            if let Some(v) = m["value"].as_str().filter(|v| !v.is_empty())
                && !info.contains_key(v)
            {
                info.insert(v.to_owned(), m.clone());
                order.push(v.to_owned());
            }
        };
        for m in input.claude.iter().chain(input.host_models) {
            put(m, &mut info);
        }
        let default = info
            .get("default")
            .and_then(|d| d["resolvedModel"].as_str())
            .map(str::to_owned);
        let listed_now: Vec<Value> = order.iter().map(|v| info[v].clone()).collect();
        let want = input
            .model
            .filter(|m| *m != "default")
            .map(str::to_owned)
            .or(default);
        let hit = want.as_ref().map(|want| {
            listed_now
                .iter()
                .filter(|m| m["value"] != "default")
                .find(|m| m["value"] == want.as_str() || m["resolvedModel"] == want.as_str())
                .and_then(|m| m["value"].as_str().map(str::to_owned))
                .or_else(|| {
                    let claude: Vec<Value> = listed_now
                        .iter()
                        .filter(|m| m["value"] != "default")
                        .cloned()
                        .collect();
                    claude_match(want, &claude).and_then(|m| m["value"].as_str().map(str::to_owned))
                })
                .unwrap_or_else(|| want.clone())
        });

        // (provider_choices: the chat's host's own providers, then every other member's)
        let mut found: Vec<ProviderModels> = Vec::new();
        let own_models: Vec<Value> = order
            .iter()
            .map(|v| info[v].clone())
            .filter(|m| {
                let v = m["value"].as_str().unwrap_or("");
                v != "default" && proxied(v).is_none() && !v.starts_with("openai/mesh-")
            })
            .collect();
        let host_key = input.host_id.unwrap_or("here");
        for (pid, pname, ms) in group(&own_models) {
            found.push((
                format!("{host_key}|{pid}"),
                input.host_name.to_owned(),
                pname,
                ms,
            ));
        }
        for member in input.mesh {
            if Some(member.id.as_str()) == input.host_id {
                continue;
            }
            for p in &member.providers {
                if p["models"].as_array().is_none_or(Vec::is_empty) {
                    continue;
                }
                let (pid, models) = elsewhere(p, &member.id);
                let pname = p["name"]
                    .as_str()
                    .or(p["id"].as_str())
                    .unwrap_or("")
                    .to_owned();
                let models = models
                    .into_iter()
                    .map(|mut m| {
                        m["providerName"] = json!(format!("{} / {pname}", member.name));
                        m
                    })
                    .collect();
                found.push((
                    format!("{}|{}", member.id, p["id"].as_str().unwrap_or(&pid)),
                    member.name.clone(),
                    pname,
                    models,
                ));
            }
        }
        let mut provider_index: BTreeMap<String, String> = BTreeMap::new();
        let mut named: BTreeMap<String, (String, String)> = BTreeMap::new();
        for (k, host, label, ms) in &found {
            named.insert(k.clone(), (host.clone(), label.clone()));
            for m in ms {
                let v = m["value"].as_str().unwrap_or("").to_owned();
                provider_index.entry(v.clone()).or_insert_with(|| k.clone());
                info.entry(v.clone()).or_insert_with(|| m.clone());
                if !order.contains(&v) {
                    order.push(v);
                }
            }
        }
        let all: Vec<Value> = order.iter().map(|v| info[v].clone()).collect();
        let mut shown = input.pending.map(str::to_owned).or(hit);
        if shown.as_deref() == Some("codex/default") {
            shown = info
                .get("codex/default")
                .and_then(|m| m["resolvedModel"].as_str())
                .map(|d| format!("codex/{d}"));
        }
        let info_of = |v: &str| {
            info.get(v)
                .cloned()
                .unwrap_or_else(|| json!({"value": v, "displayName": model_name(v, &all)}))
        };
        let pid = shown.as_deref().and_then(|s| provider_of(&info_of(s)));
        // (every model with a provider: the chat's host's Apple model, then the providers' in their order)
        let mut offered: Vec<Value> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let apples = order
            .iter()
            .filter(|v| {
                !provider_index.contains_key(*v)
                    && provider_of(&info[*v]).as_deref() == Some("apple")
            })
            .map(|v| info[v].clone());
        for m in apples.chain(found.iter().flat_map(|(_, _, _, ms)| ms.clone())) {
            let v = m["value"].as_str().unwrap_or("").to_owned();
            if seen.insert(v.clone()) {
                offered.push(info.get(&v).cloned().unwrap_or(m));
            }
        }
        if let (Some(_), Some(s)) = (&pid, &shown)
            && !seen.contains(s)
        {
            offered.push(info_of(s));
        }
        let kinds = alike(&offered, shown.as_deref());
        let mut own: Vec<Value> = order
            .iter()
            .filter(|v| !matches!(v.as_str(), "default" | "codex/default") && !seen.contains(*v))
            .map(|v| info[v].clone())
            .filter(|m| provider_of(m).is_none())
            .collect();
        let same_row = match (&shown, &pid) {
            (Some(s), None) => claude_match(s, &own).cloned(),
            _ => None,
        };
        if let (Some(s), None, None) = (&shown, &pid, &same_row) {
            own.push(info_of(s));
        }
        let pick = same_row
            .as_ref()
            .and_then(|m| m["value"].as_str().map(str::to_owned))
            .or_else(|| shown.clone());
        let mut listed: Vec<Value> = own;
        listed.extend(kinds.iter().map(|(lead, _)| lead.clone()));
        let others: Vec<Value> = listed
            .iter()
            .filter(|m| provider_of(m).is_some())
            .cloned()
            .collect();
        let names: Vec<(String, String)> = listed
            .iter()
            .map(|m| {
                let v = m["value"].as_str().unwrap_or("").to_owned();
                let name = if provider_of(m).is_some() {
                    told_apart(m, &others)
                } else {
                    m["displayName"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| model_name(&v, &all))
                };
                (v, name)
            })
            .collect();
        // (families in the order their first model was given; models in theirs inside a family)
        let mut family_order: Vec<String> = Vec::new();
        let mut rows: Vec<(usize, usize, ModelRow)> = names
            .iter()
            .enumerate()
            .map(|(i, (v, name))| {
                let (_, fam) = family(v, name);
                if !family_order.contains(&fam) {
                    family_order.push(fam.clone());
                }
                let place = family_order.iter().position(|f| *f == fam).unwrap();
                (
                    place,
                    i,
                    ModelRow {
                        value: v.clone(),
                        name: name.clone(),
                        slug: model_slug(v, &all),
                        icon: icon(v, name),
                        haystack: format!("{v} {name} {fam}").to_lowercase(),
                        family: fam,
                    },
                )
            })
            .collect();
        rows.sort_by_key(|(place, i, _)| (*place, *i));

        // (the provider picker: where shown runs, each provider that has it, by host)
        let copies: Vec<Value> = if pid.is_some() {
            kinds
                .iter()
                .find(|(_, ms)| {
                    ms.iter()
                        .any(|m| Some(m["value"].as_str().unwrap_or("")) == shown.as_deref())
                })
                .map(|(_, ms)| ms.clone())
                .unwrap_or_default()
        } else {
            vec![]
        };
        let mut hosts: Vec<(String, String, Vec<(String, String)>)> = Vec::new();
        let mut alike_keys = BTreeMap::new();
        let mut provider_pick = None;
        for m in copies {
            let v = m["value"].as_str().unwrap_or("").to_owned();
            let (k, host, label) = match provider_index.get(&v) {
                Some(k) => {
                    let (host, label) = named[k].clone();
                    (k.clone(), host, label)
                }
                None => {
                    let p = provider_of(&m).unwrap_or_default();
                    let there = proxied(&v).map(|(member, _)| member.to_owned());
                    (
                        format!(
                            "{}|{p}",
                            there.clone().unwrap_or_else(|| host_key.to_owned())
                        ),
                        there.unwrap_or_else(|| input.host_name.to_owned()),
                        provider_name(&p),
                    )
                }
            };
            if alike_keys.contains_key(&k) {
                continue;
            }
            let host_id = k.split('|').next().unwrap_or("").to_owned();
            match hosts.iter_mut().find(|(id, _, _)| *id == host_id) {
                Some((_, _, items)) => items.push((k.clone(), label)),
                None => hosts.push((host_id, host, vec![(k.clone(), label)])),
            }
            if Some(v.as_str()) == shown.as_deref() {
                provider_pick = Some(k.clone());
            }
            alike_keys.insert(k, v);
        }
        Self {
            rows: rows.into_iter().map(|(_, _, r)| r).collect(),
            pick,
            providers: hosts
                .into_iter()
                .map(|(_, host, items)| (host, items))
                .collect(),
            provider_pick,
            alike: alike_keys,
            info,
        }
    }

    /// The picked row.
    pub fn picked(&self) -> Option<&ModelRow> {
        let pick = self.pick.as_deref()?;
        self.rows.iter().find(|r| r.value == pick)
    }

    /// The provider picker is greyed: only one provider has the chat's model.
    /// The provider picker's rows: (key, "host / provider" cut in the middle past 24 characters).
    pub fn provider_rows(&self) -> Vec<(String, String)> {
        self.providers
            .iter()
            .flat_map(|(host, list)| {
                list.iter().map(move |(key, name)| {
                    (key.clone(), cut_middle(&format!("{host} / {name}"), 24))
                })
            })
            .collect()
    }

    pub fn provider_only(&self) -> bool {
        self.alike.len() == 1
    }

    /// The provider picker's tooltip.
    pub fn provider_tip(&self) -> String {
        say(
            if self.provider_only() {
                "chat_header.provider_tip_only"
            } else {
                "chat_header.provider_tip"
            },
            &[],
        )
    }

    /// The picked model's info (its effort levels, its fast mode, its window).
    pub fn picked_info(&self) -> Option<&Value> {
        self.info.get(self.pick.as_deref()?)
    }
}

/// What a host's chat's pickers are built from, as the network has it now.
#[derive(Clone, Debug, Default)]
pub struct HostModels {
    /// Claude's models as the host last heard them (its info's init), till the chat's own agent says.
    pub claude: Vec<Value>,
    pub host_models: Vec<Value>,
    pub host_id: Option<String>,
    pub host_name: String,
    pub mesh: Vec<MeshHost>,
    /// It takes set_permission_mode for any program (the Mode picker shown for Pi's too).
    pub takes_modes: bool,
}

impl HostModels {
    pub fn read(app: &crate::state::AppState, host: &str) -> Self {
        let remote = app.hosts.remotes.get(host);
        let info = remote
            .and_then(|r| r.info.as_ref())
            .and_then(|i| serde_json::to_value(i).ok())
            .unwrap_or(Value::Null);
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let here = app
            .hosts
            .here_alive()
            .and_then(|r| r.info.as_ref())
            .and_then(|i| serde_json::to_value(i).ok())
            .unwrap_or(Value::Null);
        let mut mesh: Vec<MeshHost> = list(&here["mesh"]["members"])
            .iter()
            .filter_map(|m| {
                Some(MeshHost {
                    id: m["id"].as_str()?.to_owned(),
                    name: m["name"].as_str().unwrap_or("").to_owned(),
                    here: m["id"] == here["id"],
                    providers: list(&m["providers"]),
                })
            })
            .collect();
        if let Some(id) = here["id"].as_str()
            && !mesh.iter().any(|m| m.id == id)
        {
            mesh.insert(
                0,
                MeshHost {
                    id: id.to_owned(),
                    name: here["name"].as_str().unwrap_or("").to_owned(),
                    here: true,
                    providers: list(&here["providers"]),
                },
            );
        }
        Self {
            claude: list(&info["init"]["models"]),
            host_models: list(&info["models"]),
            host_id: info["id"].as_str().map(str::to_owned),
            host_name: remote
                .map(|r| {
                    if r.mine() {
                        say("senders.local", &[])
                    } else {
                        r.label().unwrap_or(&r.key).to_owned()
                    }
                })
                .unwrap_or_default(),
            mesh,
            takes_modes: list(&info["ops"])
                .iter()
                .any(|o| o == "set_permission_mode"),
        }
    }

    /// The pickers' input, claude: the chat's agent's own list where it's said one.
    pub fn input<'a>(
        &'a self,
        claude: &'a [Value],
        model: Option<&'a str>,
        pending: Option<&'a str>,
    ) -> MenuInput<'a> {
        MenuInput {
            claude: if claude.is_empty() {
                &self.claude
            } else {
                claude
            },
            host_models: &self.host_models,
            host_id: self.host_id.as_deref(),
            host_name: &self.host_name,
            mesh: &self.mesh,
            model,
            pending,
        }
    }
}

/// The rows a search shows (Palette.shown): every word typed found in its value, name or family's name, case ignored.
pub fn search(rows: &[ModelRow], query: &str) -> Vec<usize> {
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    rows.iter()
        .enumerate()
        .filter(|(_, r)| words.iter().all(|w| r.haystack.contains(w.as_str())))
        .map(|(i, _)| i)
        .collect()
}

/// Whether row `at` of those shown carries its family's heading: the first of each family as shown.
pub fn heading_at(rows: &[ModelRow], shown: &[usize], at: usize) -> bool {
    at == 0 || rows[shown[at]].family != rows[shown[at - 1]].family
}

/// What a model change does to the chat (on_model_changed): a set_model on its agent (the same program), a new
/// conversation on its host (another program; a Bot: rotated), or nothing yet (picked mid-turn, it waits for the
/// turn's end).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelChange {
    Same,
    SetModel,
    NewConversation,
    Rotate,
    AfterTurn,
}

pub fn model_change(was: Option<&str>, value: &str, busy: bool, bot: bool) -> ModelChange {
    let was_value = was.unwrap_or("default");
    if was == Some(value) {
        return ModelChange::Same;
    }
    let other_program = program(value) != program(was_value);
    if other_program && busy {
        return ModelChange::AfterTurn;
    }
    if other_program {
        return if bot {
            ModelChange::Rotate
        } else {
            ModelChange::NewConversation
        };
    }
    if busy
        && (program(value) == "pi"
            || proxied(value).map(|p| p.0) != proxied(was_value).map(|p| p.0))
    {
        return ModelChange::AfterTurn;
    }
    ModelChange::SetModel
}

/// The quiet note a model change leaves: "Model → Opus 5.5", or ": a new conversation".
pub fn model_note(name: &str, new_conversation: bool) -> String {
    say(
        if new_conversation {
            "chat_header.model_note_new"
        } else {
            "chat_header.model_note"
        },
        &[("name", name.into())],
    )
}

/// The Effort menu (sync_effort_choices): the levels the model supports, in its order, the chosen one (or the model's
/// default) ticked; a model with none: "Effort", greyed, its tooltip saying so; hidden for a program with none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffortMenu {
    /// (value, its words).
    pub levels: Vec<(String, String)>,
    pub selected: Option<String>,
    pub sensitive: bool,
    pub visible: bool,
    pub tooltip: String,
    /// What the face says.
    pub face: String,
}

impl EffortMenu {
    /// info: the picked model's; chosen: the chat's effort (a Mac-local model's own level for pi); model_name: what
    /// the picker shows.
    pub fn new(info: Option<&Value>, chosen: Option<&str>, model_name: &str, value: &str) -> Self {
        let levels: Vec<String> = info
            .filter(|m| m["supportsEffort"] == true)
            .and_then(|m| m["supportedEffortLevels"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let visible = program(value) == "claude" || !levels.is_empty();
        if levels.is_empty() {
            let model = if model_name.is_empty() {
                say("chat_header.this_model", &[])
            } else {
                model_name.to_owned()
            };
            return Self {
                face: say("meta_settings.effort", &[]),
                tooltip: say("meta_settings.no_effort", &[("model", model.into())]),
                visible,
                ..Self::default()
            };
        }
        let default = info.and_then(|m| m["defaultEffort"].as_str());
        // (none chosen and no default: the first level, as the Python picker's dropdown shows its first choice)
        let selected = chosen
            .filter(|c| levels.iter().any(|l| l == c))
            .or(default.filter(|d| levels.iter().any(|l| l == d)))
            .map(str::to_owned)
            .or_else(|| levels.first().cloned());
        Self {
            face: selected
                .as_deref()
                .map(crate::chat::effort_label)
                .unwrap_or_default(),
            levels: levels
                .iter()
                .map(|l| (l.clone(), crate::chat::effort_label(l)))
                .collect(),
            selected,
            sensitive: true,
            visible,
            tooltip: say("chat_header.effort_tip", &[]),
        }
    }
}

/// The quiet note an effort picked leaves: "Thinking effort → High effort".
pub fn effort_note(level: &str) -> String {
    say(
        "chat_header.effort_note",
        &[("label", crate::chat::effort_label(level).into())],
    )
}

/// The Mode menu (sync_mode, sync_local): the modes the chat's program offers, the chat's ticked (a mode another
/// program offers, Codex's and agy's shown as Manual); hidden for a program with none unless its host takes
/// set_permission_mode.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModeMenu {
    pub modes: Vec<(&'static str, String)>,
    pub selected: Option<String>,
    pub visible: bool,
}

impl ModeMenu {
    pub fn new(value: &str, mode: Option<&str>, host_takes_modes: bool) -> Self {
        let prog = program(value);
        let modes = crate::chat::permission_modes(Some(value));
        let selected = mode.map(|m| {
            if matches!(prog, "codex" | "antigravity") && !modes.iter().any(|(v, _)| *v == m) {
                "default".to_owned()
            } else if !matches!(prog, "claude" | "codex" | "antigravity") && !host_takes_modes {
                "default".to_owned()
            } else {
                m.to_owned()
            }
        });
        Self {
            visible: matches!(prog, "claude" | "codex" | "antigravity") || host_takes_modes,
            modes,
            selected,
        }
    }

    pub fn label(&self, mode: &str) -> String {
        self.modes
            .iter()
            .find(|(v, _)| *v == mode)
            .map_or_else(|| mode.to_owned(), |(_, l)| l.clone())
    }
}

/// The note a mode taken leaves: "Permission mode → Plan".
pub fn mode_note(label: &str) -> String {
    say("chat_header.mode_note", &[("mode", label.into())])
}

/// claude said no to a mode (mode_refused): the note, and the mode the picker goes back to (the one it's still in).
pub fn mode_refused(
    menu: &ModeMenu,
    value: &str,
    error: Option<&str>,
    was: Option<&str>,
) -> (String, Option<String>) {
    let why = error
        .filter(|e| !e.is_empty())
        .map(|e| {
            e.rsplit(" because ")
                .next()
                .unwrap_or(e)
                .trim_end_matches('.')
                .to_owned()
        })
        .unwrap_or_else(|| say("chat_header.claude_said_no", &[]));
    let mode = menu.label(value);
    match was {
        Some(was) => (
            say(
                "chat_header.mode_refused_still",
                &[
                    ("mode", mode.into()),
                    ("why", why.into()),
                    ("was", menu.label(was).into()),
                ],
            ),
            Some(was.to_owned()),
        ),
        None => (
            say(
                "chat_header.mode_refused",
                &[("mode", mode.into()), ("why", why.into())],
            ),
            None,
        ),
    }
}

/// A mode picked, sent to the chat's agent (windowdrafts.set_mode's request): the chat, the request's id, the mode,
/// and the one it was in (where a refusal puts the picker back).
#[derive(Clone, Debug, PartialEq)]
pub struct ModeAsk {
    pub chat: crate::state::HostItem,
    pub request: String,
    pub value: String,
    pub was: Option<String>,
}

/// What the agent said to a ModeAsk: taken (mode_taken's note), or refused (mode_refused's note, and the mode the
/// picker goes back to).
#[derive(Clone, Debug, PartialEq)]
pub enum ModeAnswer {
    Taken(String),
    Refused { note: String, back: Option<String> },
}

impl ModeAsk {
    /// Its answer, once the agent's given one.
    pub fn answer(&self, app: &crate::state::AppState, menu: &ModeMenu) -> Option<ModeAnswer> {
        Some(match crate::chat::control_answer(app, &self.chat, &self.request)? {
            Ok(_) => ModeAnswer::Taken(mode_note(&menu.label(&self.value))),
            Err(error) => {
                let (note, back) = mode_refused(menu, &self.value, Some(&error), self.was.as_deref());
                ModeAnswer::Refused { note, back }
            }
        })
    }
}

/// The context meter (chatparts.ContextUsage): the count in the bar ("24k / 200k", "— / 200k" before the session says,
/// "—" with no window known), its fill, its tooltip; a model with no window: no bar, "context: 24k".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meter {
    pub text: String,
    pub fill: f64,
    pub tooltip: String,
    /// Shown as the label alone, with no bar.
    pub no_limit: bool,
    /// Past the window: Context Exhausted shows over the composer once no turn runs.
    pub over: bool,
    /// The level the fill's at: 0 under 60%, 1 past it, 2 past 85% (the bar's ctx-low, ctx-mid, ctx-high).
    pub level: u8,
}

impl Meter {
    /// usage: the session's context (ContextUsage); window: its model's window as far as it's known, before.
    pub fn new(usage: Option<&Value>, window: Option<u64>, outgrown: bool) -> Self {
        let mut meter = Self::default();
        if let Some(u) = usage {
            let used = u["totalTokens"].as_u64();
            let total = u["maxTokens"].as_u64().unwrap_or(0);
            if total == 0 && u["showWithoutLimit"] == true {
                meter.no_limit = true;
                meter.text = match used {
                    Some(used) => say(
                        "context_usage.used_no_limit",
                        &[("used", fmt_tokens(used).into())],
                    ),
                    None => say("context_usage.unknown_no_limit", &[]),
                };
                meter.tooltip = say("context_usage.tooltip", &[]);
                return meter;
            }
            if total > 0 {
                let used = used.unwrap_or(0);
                meter.over = used > total;
                meter.text = say(
                    "context_usage.count",
                    &[
                        ("used", fmt_tokens(used).into()),
                        ("total", fmt_tokens(total).into()),
                    ],
                );
                meter.fill = (used as f64 / total as f64).min(1.0);
                let categories: Vec<String> = u["categories"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| c["tokens"].as_u64().unwrap_or(0) > 0 && c["kind"] != "deferred")
                    .map(|c| {
                        format!(
                            "{}: {}",
                            c["name"].as_str().unwrap_or(""),
                            fmt_tokens(c["tokens"].as_u64().unwrap_or(0))
                        )
                    })
                    .collect();
                meter.tooltip = say(
                    "context_usage.usage_percent",
                    &[
                        (
                            "percent",
                            format!("{:.0}%", used as f64 / total as f64 * 100.0).into(),
                        ),
                        ("categories", categories.join("\n").into()),
                    ],
                );
                if outgrown {
                    meter.fill = 1.0;
                }
                meter.level = if meter.fill > 0.85 {
                    2
                } else if meter.fill > 0.6 {
                    1
                } else {
                    0
                };
                return meter;
            }
        }
        meter.text = match window {
            Some(total) => say(
                "context_usage.window_only",
                &[("total", fmt_tokens(total).into())],
            ),
            None => say("context_usage.nothing", &[]),
        };
        meter.tooltip = match window {
            Some(total) => say("context_usage.window_known", &[("total", total.into())]),
            None => say("context_usage.tooltip", &[]),
        };
        if outgrown {
            meter.fill = 1.0;
            meter.level = 2;
        }
        meter
    }
}

/// The working dots (windowproc.sync_dots): moving only while the agent's really at it (it said something in the last
/// 15 s, or a call or subagent of its runs); one amber dot, still, while it waits on you; three grey ones, still,
/// while the turn's open and nothing's coming; none between turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dots {
    #[default]
    None,
    Working,
    Asking,
    Quiet(u64),
}

/// Seconds since the agent last said anything past which a turn with nothing running isn't working.
pub const ACTIVE_S: f64 = 15.0;

pub fn dots(busy: bool, asking: bool, since_heard: f64, running: bool) -> Dots {
    if !busy {
        Dots::None
    } else if asking {
        Dots::Asking
    } else if since_heard < ACTIVE_S || running {
        Dots::Working
    } else {
        Dots::Quiet(since_heard as u64)
    }
}

impl Dots {
    /// Its tooltip.
    pub fn tip(self) -> String {
        match self {
            Self::None => String::new(),
            Self::Working => say("common.working", &[]),
            Self::Asking => say("status_bar.needs_you", &[]),
            Self::Quiet(s) => say("status_bar.quiet", &[("seconds", s.into())]),
        }
    }

    /// What's drawn at this step (0..3) of the 0.35 s cycle: lit dots of three (the unlit ones keep their room).
    pub fn lit(self, step: u8) -> u8 {
        match self {
            Self::None => 0,
            Self::Working => step % 3 + 1,
            Self::Asking => 1,
            Self::Quiet(_) => 3,
        }
    }
}

/// The step the working dots take, in ms.
pub const DOTS_MS: u64 = 350;

/// What the chat's spent, as the status bar says it (cost_said): "$0.0125"; a model run on your own machines that's
/// spent nothing, "$0.00 (local)".
pub fn cost(total: f64, model: Option<&str>) -> String {
    if total == 0.0 && model.is_some_and(runs_free) {
        say("status_bar.cost_local", &[])
    } else {
        say("status_bar.cost", &[("cost", format!("{total:.4}").into())])
    }
}

/// The last turn's summary after the folder: "3 turns · 4.2s · ↓ 12.4k / ↑ 950 tok" (h_result: what it read, cache
/// included, and what it wrote).
pub fn last_turn(result: &Value) -> String {
    let u = &result["usage"];
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    let read = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
    say(
        "status_bar.last_turn",
        &[
            ("turns", result["num_turns"].as_u64().unwrap_or(0).into()),
            (
                "seconds",
                format!(
                    "{:.1}",
                    result["duration_ms"].as_f64().unwrap_or(0.0) / 1000.0
                )
                .into(),
            ),
            ("used", fmt_tokens(read).into()),
            ("written", fmt_tokens(n("output_tokens")).into()),
        ],
    )
}

/// "<N> tools" right after claude starts (its init).
pub fn tools_said(n: usize) -> String {
    format!("{n} tools")
}

/// The host label's tooltip: what it is, its address for another host's, and the account its chat runs under.
pub fn host_tip(address: Option<&str>, account: Option<&str>) -> String {
    let mut tip = match address {
        Some(a) => say("status_bar.host_tip_at", &[("address", a.into())]),
        None => say("status_bar.host_tip", &[]),
    };
    if let Some(name) = account {
        tip.push('\n');
        tip.push_str(&say("subscriptions.account_line", &[("name", name.into())]));
    }
    tip
}

/// The background tasks button (update_tasks_indicator): its label, "⚙ 2 background processes · 1 subagent running",
/// and its tooltip, each task's description then "Click to open the side panel"; None while nothing runs. tasks:
/// (is a subagent, description or id).
pub fn tasks(tasks: &[(bool, String)]) -> Option<(String, String)> {
    if tasks.is_empty() {
        return None;
    }
    let agents = tasks.iter().filter(|(a, _)| *a).count();
    let procs = tasks.len() - agents;
    let mut parts = Vec::new();
    if procs > 0 {
        parts.push(say("status_bar.processes", &[("n", procs.into())]));
    }
    if agents > 0 {
        parts.push(say("status_bar.subagents", &[("n", agents.into())]));
    }
    let label = say("status_bar.running", &[("tasks", parts.join(" · ").into())]);
    let mut tip = vec![label.clone()];
    tip.extend(tasks.iter().map(|(_, d)| d.clone()));
    tip.push(say("status_bar.open_panel", &[]));
    Some((label, tip.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude() -> Vec<Value> {
        vec![
            json!({"value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default"}),
            json!({"value": "opus", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5",
                   "description": "Opus 5.5 · most capable",
                   "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high"], "defaultEffort": "medium"}),
            json!({"value": "haiku", "resolvedModel": "claude-haiku-4-5", "displayName": "Haiku 4.5"}),
        ]
    }

    #[test]
    fn names_one_way() {
        assert_eq!(id_name("claude-opus-4-7").as_deref(), Some("Opus 4.7"));
        assert_eq!(model_name("claude-opus-5-5", &claude()), "Opus 5.5");
        assert_eq!(model_name("ollama/qwen3:4b", &[]), "qwen3:4b");
        assert_eq!(model_slug("opus", &claude()), "claude-opus-5-5");
        assert_eq!(family("codex/default", "Codex (default model)").1, "GPT");
        assert_eq!(
            family("antigravity/claude-opus", "Claude Opus").1,
            "Antigravity"
        );
        assert_eq!(family("mystery", "Mystery").1, "Other");
    }

    #[test]
    fn a_chats_id_ticks_claudes_row_once() {
        let menu = ModelMenu::build(&MenuInput {
            claude: &claude(),
            model: Some("claude-opus-5-5"),
            host_name: "local",
            ..MenuInput::default()
        });
        assert_eq!(menu.pick.as_deref(), Some("opus"));
        assert_eq!(menu.rows.len(), 2);
        assert!(menu.alike.is_empty());
        // (the default: what it resolves to)
        let menu = ModelMenu::build(&MenuInput {
            claude: &claude(),
            host_name: "local",
            ..MenuInput::default()
        });
        assert_eq!(menu.pick.as_deref(), Some("opus"));
    }

    #[test]
    fn the_same_model_on_two_hosts_is_one_row_with_both_providers() {
        let mesh = vec![
            MeshHost {
                id: "aaaaaaaa1".into(),
                name: "studio".into(),
                here: false,
                providers: vec![json!({"id": "apple", "kind": "apple", "name": "Apple",
                    "models": [{"value": "apple", "displayName": "Apple Foundation Model", "window": 4096, "version": "3"}]})],
            },
            MeshHost {
                id: "bbbbbbbb2".into(),
                name: "laptop".into(),
                here: false,
                providers: vec![json!({"id": "apple", "kind": "apple", "name": "Apple",
                    "models": [{"value": "apple", "displayName": "Apple Foundation Model", "window": 4096, "version": "3"}]})],
            },
        ];
        let menu = ModelMenu::build(&MenuInput {
            claude: &claude(),
            host_id: Some("me"),
            host_name: "local",
            mesh: &mesh,
            model: Some("agent/aaaaaaaa1/apple"),
            ..MenuInput::default()
        });
        let apple: Vec<&ModelRow> = menu.rows.iter().filter(|r| r.family == "Apple").collect();
        assert_eq!(apple.len(), 1);
        assert_eq!(apple[0].name, "Apple Foundation Model");
        assert_eq!(menu.alike.len(), 2);
        assert_eq!(menu.provider_pick.as_deref(), Some("aaaaaaaa1|apple"));
        assert_eq!(menu.providers.len(), 2);
        // (families as first given: Claude's, then Apple)
        assert_eq!(menu.rows[0].family, "Claude");
        let shown = search(&menu.rows, "apple model");
        assert_eq!(shown.len(), 1);
        assert!(heading_at(&menu.rows, &shown, 0));
    }

    #[test]
    fn efforts_modes_and_changes() {
        let menu = ModelMenu::build(&MenuInput {
            claude: &claude(),
            host_name: "local",
            ..MenuInput::default()
        });
        let e = EffortMenu::new(menu.picked_info(), None, "Opus 5.5", "opus");
        assert_eq!(e.selected.as_deref(), Some("medium"));
        assert_eq!(e.levels.len(), 3);
        let none = EffortMenu::new(menu.info.get("haiku"), None, "Haiku 4.5", "haiku");
        assert!(!none.sensitive && none.visible);
        assert_eq!(none.tooltip, "Haiku 4.5 has no effort setting");
        let modes = ModeMenu::new("codex/gpt-5", Some("plan"), false);
        assert_eq!(modes.selected.as_deref(), Some("default"));
        assert_eq!(modes.modes.len(), 3);
        let claude_modes = ModeMenu::new("opus", Some("auto"), false);
        let (note, back) = mode_refused(
            &claude_modes,
            "bypassPermissions",
            Some("Cannot set mode because the session was not launched with bypass."),
            Some("auto"),
        );
        assert_eq!(back.as_deref(), Some("auto"));
        assert!(note.contains("(still Auto)"));
        assert_eq!(
            model_change(Some("opus"), "haiku", false, false),
            ModelChange::SetModel
        );
        assert_eq!(
            model_change(Some("opus"), "codex/gpt-5", true, false),
            ModelChange::AfterTurn
        );
        assert_eq!(
            model_change(Some("opus"), "codex/gpt-5", false, true),
            ModelChange::Rotate
        );
    }

    #[test]
    fn status_bar_words() {
        let m = Meter::new(
            Some(&json!({"totalTokens": 130000, "maxTokens": 200000})),
            None,
            false,
        );
        assert_eq!(m.text, "130k / 200k");
        assert_eq!(m.level, 1);
        let m = Meter::new(None, Some(200000), false);
        assert_eq!(m.text, "— / 200k");
        assert_eq!(Meter::new(None, None, false).text, "—");
        let m = Meter::new(
            Some(&json!({"totalTokens": 9000, "maxTokens": 8000})),
            None,
            false,
        );
        assert!(m.over && m.fill == 1.0);
        assert_eq!(cost(0.0, Some("ollama/x")), "$0.00 (local)");
        assert_eq!(cost(0.0125, Some("opus")), "$0.0125");
        assert_eq!(dots(true, false, 20.0, false), Dots::Quiet(20));
        assert_eq!(dots(true, false, 2.0, false).lit(1), 2);
        let (label, tip) = tasks(&[
            (false, "npm test".into()),
            (true, "explore".into()),
            (false, "b".into()),
        ])
        .unwrap();
        assert_eq!(label, "⚙ 2 background processes · 1 subagent running");
        assert!(tip.ends_with("Click to open the side panel"));
        assert_eq!(
            last_turn(
                &json!({"num_turns": 3, "duration_ms": 4200, "usage": {"input_tokens": 12000, "cache_read_input_tokens": 400, "output_tokens": 950}})
            ),
            "3 turns · 4.2s · ↓ 12.4k / ↑ 950 tok"
        );
    }
}

/// text cut to n characters in its middle, an ellipsis where it's cut.
pub fn cut_middle(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= n {
        return text.to_owned();
    }
    let keep = n.saturating_sub(1);
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}
