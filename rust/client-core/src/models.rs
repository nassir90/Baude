//! The model picker's models: Claude's own list as its initialize said it (else as the
//! host last heard it), its "default" alias dropped and the model it resolves to shown in its place; each model's
//! family (schema/icons/models/families.json: the icon drawn beside it); and its effort levels and fast mode.

use std::{collections::{BTreeSet, HashMap}, sync::OnceLock};

use baude_wire::types::{ListedModel, ProviderModel};
use regex_lite::Regex;
use serde::{Deserialize, Serialize};

use crate::state::AppState;

/// A model descriptor as an agent's `initialize` response or a host's `Info.models` reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawModel {
    #[serde(default)]
    pub value: String,
    #[serde(default, rename = "resolvedModel")]
    pub resolved_model: Option<String>,
    #[serde(default, rename = "displayName")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, rename = "supportsEffort")]
    pub supports_effort: Option<bool>,
    #[serde(default, rename = "supportedEffortLevels")]
    pub supported_effort_levels: Option<Vec<String>>,
    #[serde(default, rename = "defaultEffort")]
    pub default_effort: Option<String>,
    #[serde(default, rename = "supportsFastMode")]
    pub supports_fast_mode: Option<bool>,
    /// Its context window, version and Ollama digest (a provider's): what tells two models of one name apart (P194-1).
    #[serde(default)]
    pub window: Option<i64>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub digest: Option<String>,
}

impl From<&ListedModel> for RawModel {
    fn from(m: &ListedModel) -> Self {
        Self {
            value: m.value.clone(),
            resolved_model: m.resolved_model.clone(),
            display_name: m.display_name.clone(),
            description: m.description.clone(),
            supports_effort: m.supports_effort,
            supported_effort_levels: m.supported_effort_levels.clone(),
            default_effort: m.default_effort.clone().flatten(),
            supports_fast_mode: m.supports_fast_mode,
            ..Self::default()
        }
    }
}

impl From<&ProviderModel> for RawModel {
    fn from(model: &ProviderModel) -> Self {
        Self {
            value: model.value.clone(),
            display_name: model.display_name.clone(),
            window: model.window.as_ref().and_then(|w| w.as_number().as_i64()),
            version: model.version.clone(),
            digest: model.digest.clone(),
            ..Self::default()
        }
    }
}

impl RawModel {
    /// Its name: what its host calls it, else as its id reads.
    pub fn name(&self) -> String {
        self.display_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| unlisted_name(&self.value))
    }
}

/// The model another host runs for this one (agent/<member>/<its value>): its value there.
fn elsewhere(value: &str) -> Option<&str> {
    value.strip_prefix("agent/")?.split_once('/').map(|(_, inner)| inner).filter(|inner| !inner.is_empty())
}

/// A model's id as it reads as a name (families.json's names): claude-opus-4-7 is "Opus 4.7", gpt-5.4-codex
/// "GPT 5.4 codex"; None where none says.
fn id_name(id: &str) -> Option<String> {
    let (whole, said) = families().names.iter().find_map(|(whole, said)| Some((whole.captures(id)?, said)))?;
    let mut out = said.clone();
    for group in 1..whole.len() {
        let part = whole.get(group).map_or("", |m| m.as_str()).replace(['-', '_'], " ");
        let mut letters = part.chars();
        let part: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
        out = out.replace(&format!("{{{group}}}"), &part);
    }
    Some(out)
}

/// The name of a model no host lists: as its id reads, else its name to what serves it ("qwen3:4b" for
/// "ollama/qwen3:4b"). The same in every place a model is named, so a value is never shown raw.
pub fn unlisted_name(value: &str) -> String {
    if let Some(inner) = elsewhere(value) {
        return unlisted_name(inner);
    }
    match value {
        "apple" => return crate::copy::say("programs.apple", &[]),
        "codex/default" => return crate::copy::say("programs.codex", &[]),
        "antigravity/default" => return crate::copy::say("programs.antigravity", &[]),
        _ => {}
    }
    let id = slug(value);
    id_name(value).or_else(|| id_name(id)).unwrap_or_else(|| id.to_owned())
}

/// What a model's called by what serves it: its value less where it runs ("qwen3:4b" of "ollama/qwen3:4b").
pub fn slug(value: &str) -> &str {
    let value = elsewhere(value).unwrap_or(value);
    ["ollama/", "codex/", "antigravity/"]
        .iter()
        .find_map(|p| value.strip_prefix(p))
        .or_else(|| value.strip_prefix("openai/")?.split_once('/').map(|(_, id)| id))
        .filter(|id| !id.is_empty())
        .unwrap_or(value)
}

/// A model's name as listed has it (by its value, else by what it resolves to), else as its id reads.
pub fn name_among(value: &str, listed: &[RawModel]) -> String {
    listed
        .iter()
        .find(|m| m.value == value)
        // (not claude's "default", named for being it)
        .or_else(|| listed.iter().find(|m| m.value != "default" && m.resolved_model.as_deref() == Some(value)))
        .map(RawModel::name)
        .or_else(|| elsewhere(value).map(|inner| name_among(inner, listed)))
        .unwrap_or_else(|| unlisted_name(value))
}

/// Extract the `models` array from a host's `Info.init` (open JSON object from the agent's initialize reply).
pub fn models_from_init(
    // Schema Info.json `init` is an open agent initialize object (`type: ["object", "null"]`).
    init: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<RawModel> {
    init.get("models")
        .and_then(|models| serde_json::from_value::<Vec<RawModel>>(models.clone()).ok())
        .unwrap_or_default()
}

/// A host's `Info.models` as the picker reads them.
pub fn models_from_info(info: &baude_wire::types::Info) -> Vec<RawModel> {
    info.models.iter().flatten().map(RawModel::from).collect()
}

/// A model a chat can run on, as claude's initialize lists it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelChoice {
    pub value: String,
    /// The model claude runs for it (resolvedModel): what a chat's model may be named by.
    pub resolved: Option<String>,
    pub label: String,
    /// Its effort levels (empty: it has none).
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    /// It has fast mode.
    pub fast: bool,
    /// What it's picked by: its value, and where another model has its name, what tells it from that one after an @: a
    /// short form of its digest, else its window and version (P194-1).
    pub key: String,
    pub digest: Option<String>,
    window: Option<i64>,
    version: Option<String>,
}

/// What a host says of a model that tells it from another of its name.
#[derive(Clone, Debug, Default)]
pub struct Kind {
    pub(crate) version: Option<String>,
    pub(crate) digest: Option<String>,
    pub(crate) window: Option<i64>,
}

impl From<&RawModel> for Kind {
    fn from(m: &RawModel) -> Self {
        Self { version: m.version.clone(), digest: m.digest.clone().filter(|d| !d.is_empty()), window: m.window }
    }
}

impl Kind {
    /// Whether the two can be one model: nothing both say differs.
    pub fn fits(&self, other: &Kind) -> bool {
        fn differ<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
            matches!((a, b), (Some(a), Some(b)) if a != b)
        }
        !differ(&self.version, &other.version)
            && !differ(&self.digest, &other.digest)
            && !(self.digest.is_none() && other.digest.is_none() && differ(&self.window, &other.window))
    }
}

impl ModelChoice {
    /// Resolve a supported level for both the header label and the menu tick.
    pub fn shown_effort(&self, picked: Option<&str>) -> Option<String> {
        [picked, self.default_effort.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|value| self.efforts.iter().find(|level| level.as_str() == value))
            .or_else(|| self.efforts.first())
            .cloned()
    }

    fn from_raw(model: &RawModel) -> Option<Self> {
        let value = (!model.value.is_empty()).then_some(model.value.as_str())?;
        Some(Self {
            value: value.to_owned(),
            resolved: model.resolved_model.clone(),
            label: model.name(),
            efforts: (model.supports_effort != Some(false))
                .then(|| model.supported_effort_levels.clone())
                .flatten()
                .unwrap_or_default(),
            default_effort: model.default_effort.clone(),
            fast: model.supports_fast_mode == Some(true),
            key: value.to_owned(),
            digest: model.digest.clone().filter(|d| !d.is_empty()),
            window: model.window,
            version: model.version.clone(),
        })
    }

    /// Whether another listing of its name is the same model: its version and digest the same where both say one (one
    /// only one says isn't a difference). Their windows count where neither has a digest: a digest says what it is,
    /// and an Ollama model's window is only the one it's loaded with now.
    fn same_as(&self, other: &ModelChoice) -> bool {
        self.value.eq_ignore_ascii_case(&other.value) && self.kind().fits(&other.kind())
    }

    pub fn kind(&self) -> Kind {
        Kind { version: self.version.clone(), digest: self.digest.clone(), window: self.window }
    }

    /// One the list doesn't have, by the name it's given.
    fn unlisted(value: &str, label: String) -> Self {
        Self {
            value: value.to_owned(),
            resolved: None,
            label,
            efforts: Vec::new(),
            default_effort: None,
            fast: false,
            key: value.to_owned(),
            digest: None,
            window: None,
            version: None,
        }
    }

    /// Whether a chat's model (its value, or the model it resolves to) is this one.
    pub fn is(&self, model: &str) -> bool {
        self.value.eq_ignore_ascii_case(model)
            || self
                .resolved
                .as_deref()
                .is_some_and(|resolved| resolved.eq_ignore_ascii_case(model))
    }

    /// What its server or claude calls it: shown only where its name's hovered.
    pub fn slug(&self) -> &str {
        self.resolved.as_deref().unwrap_or_else(|| slug(&self.value))
    }

    /// The icon drawn beside it.
    pub fn icon(&self) -> Option<String> {
        icon(&self.value, &self.label)
    }
}

/// Claude may list an alias in initialize and its dated ID in the host
/// catalogue. Only accept a versioned name, never arbitrary description text.
fn claude_version(value: &str) -> Option<String> {
    static ID: OnceLock<Regex> = OnceLock::new();
    let id = ID.get_or_init(|| Regex::new(
        r"(?i)^(?:(?:[a-z]+\.)?anthropic[./])?claude[-_ ](opus|sonnet|haiku|fable)[-_ ]([0-9]{1,3}(?:[-_.][0-9]{1,3})*)(?:[-_@ ][0-9]{8})?(?:-v[0-9]+(?::[0-9]+)?)?(\[1m\])?$"
    ).unwrap());
    let m = id.captures(value)?;
    let long = if m.get(3).is_some() { "[1m]" } else { "" };
    Some(format!("{}-{}{}", m[1].to_ascii_lowercase(), m[2].replace(['.', '_'], "-"), long))
}

fn alias_version(model: &RawModel) -> Option<String> {
    if model.value.len() > "sonnet[1m]".len() { return None; }
    let lower = model.value.to_ascii_lowercase();
    let alias = lower.trim_end_matches("[1m]");
    if !matches!(alias, "opus" | "sonnet" | "haiku" | "fable") {
        return None;
    }
    let mut version = if let Some(resolved) = model.resolved_model.as_deref().filter(|v| v.starts_with("claude-")) {
        claude_version(resolved)?
    } else {
        static NAME: OnceLock<Regex> = OnceLock::new();
        let name = NAME.get_or_init(|| Regex::new(r"(?i)^(opus|sonnet|haiku|fable) ([0-9]+(?:\.[0-9]+)*)( \(1m context\))?$").unwrap());
        [model.description.as_deref(), model.display_name.as_deref()].into_iter().flatten().find_map(|text| {
            let m = name.captures(text.split('·').next()?.trim())?;
            if !alias.eq_ignore_ascii_case(&m[1]) { return None; }
            let long = if m.get(3).is_some() { "[1m]" } else { "" };
            Some(format!("{}-{}{}", alias, m[2].replace('.', "-"), long))
        })?
    };
    if lower.ends_with("[1m]") && !version.ends_with("[1m]") {
        version.push_str("[1m]");
    }
    Some(version)
}

/// The models a chat offers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelChoices {
    /// In claude's order, without the "default" alias.
    pub models: Vec<ModelChoice>,
    /// The model claude's own default resolves to.
    pub default: Option<String>,
    claude_rows: HashMap<String, usize>,
}

impl ModelChoices {
    /// listed: initialize's models ({value, displayName, resolvedModel, supportedEffortLevels, ...}).
    pub fn new(listed: &[RawModel]) -> Self {
        let mut choices = Self::default();
        // Keep catalogue order in the vector. Only compare rows sharing a
        // name, then reuse those groups when labelling distinct digests.
        let mut names: HashMap<String, Vec<usize>> = HashMap::new();
        // (each row's listings: another is the same model only if it is as every one of them, whichever came first)
        let mut kinds: HashMap<usize, Vec<Kind>> = HashMap::new();
        // A preferred host comes first. Keep its actual runnable value and
        // capabilities regardless of which spelling another host uses.
        let mut aliases = HashMap::new();
        for model in listed {
            if let Some(version) = alias_version(model) {
                aliases.entry(model.value.to_ascii_lowercase()).or_insert(version);
            }
        }
        let versions: BTreeSet<_> = aliases.values().collect();
        for model in listed {
            let Some(choice) = ModelChoice::from_raw(model) else {
                continue;
            };
            if choice.value == "default" {
                choices.default = choices.default.take().or(choice.resolved);
                continue;
            }
            let name = choice.value.to_lowercase();
            if !aliases.is_empty() && runs_on(&name) == "claude" {
                let identity = aliases.get(&name).cloned()
                    .or_else(|| claude_version(&choice.value).filter(|id| versions.contains(id)));
                if let Some(id) = identity {
                    let row = *choices.claude_rows.entry(id).or_insert(choices.models.len());
                    choices.claude_rows.insert(name.clone(), row);
                    if row < choices.models.len() { continue; }
                }
            }
            let group = names.entry(name).or_default();
            let kind = choice.kind();
            if let Some(&i) = group.iter().find(|i| kinds.get(i).is_some_and(|all| all.iter().all(|k| k.fits(&kind)))) {
                let same = &mut choices.models[i];
                // (the same model listed again: what the first didn't say of it learnt)
                if same.digest.is_none() {
                    same.digest = choice.digest;
                }
                same.version = same.version.take().or(choice.version);
                same.window = same.window.or(choice.window);
                kinds.entry(i).or_default().push(kind);
            } else {
                kinds.insert(choices.models.len(), vec![kind]);
                group.push(choices.models.len());
                choices.models.push(choice);
            }
        }
        for group in names.values().filter(|group| group.len() > 1) {
            told_apart(&mut choices.models, group);
        }
        choices
    }

    /// Every model the hosts offer, preferred's first: each one's claude (its initialize, else the catalog it last
    /// heard) and its other providers', then those of the hosts preferred reaches through its mesh.
    pub fn offered(app: &AppState, preferred: Option<&str>) -> Self {
        Self::offered_with(app, preferred, &[])
    }

    /// offered, and extra's models after them (a scene's: models no host here has).
    pub fn offered_with(app: &AppState, preferred: Option<&str>, extra: &[RawModel]) -> Self {
        let remotes = &app.hosts.remotes;
        let first = preferred.and_then(|id| remotes.get(id)).and_then(|host| host.info.as_ref());
        let others = remotes
            .iter()
            .filter(|(id, _)| Some(id.as_str()) != preferred)
            .filter_map(|(_, host)| host.info.as_ref());
        let mut listed: Vec<RawModel> = first.into_iter().chain(others).flat_map(host_models).collect();
        listed.extend(first.into_iter().flat_map(crate::provider_picker::elsewhere).map(|e| RawModel::from(e.model)));
        listed.extend(extra.iter().cloned());
        Self::new(&listed)
    }

    /// The hosts that offer the model picked by key (its value and, for one of several of its name, what tells it apart),
    /// preferred first if it does: where a new session on it starts (P194-1: another host's other model of the same
    /// name isn't it).
    pub fn hosts_with_key(app: &AppState, key: &str, preferred: Option<&str>) -> Vec<String> {
        let all = Self::offered(app, preferred);
        let Some(picked) = all.models.iter().find(|m| m.key == key).cloned() else {
            return Self::hosts_with(app, key, preferred);
        };
        let mut out: Vec<String> = app
            .hosts
            .remotes
            .iter()
            .filter(|(_, host)| {
                host.info.as_ref().is_some_and(|info| Self::new(&host_models(info)).models.iter().any(|m| m.same_as(&picked)))
            })
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(at) = preferred.and_then(|p| out.iter().position(|h| h == p)) {
            let first = out.remove(at);
            out.insert(0, first);
        }
        out
    }

    /// The key of a host's own model of value among these (what's shown picked for a chat on it): the one it is where
    /// several of its name are told apart; the value where it's alone.
    pub fn key_on(&self, app: &AppState, host: &str, value: &str) -> String {
        let own = app
            .hosts
            .remotes
            .get(host)
            .and_then(|r| r.info.as_ref())
            .and_then(|info| host_models(info).into_iter().find(|m| m.value.eq_ignore_ascii_case(value)))
            .and_then(|m| ModelChoice::from_raw(&m));
        self.models
            .iter()
            .filter(|m| m.value.eq_ignore_ascii_case(value))
            .find(|m| own.as_ref().is_none_or(|own| m.same_as(own)))
            .map_or_else(|| value.to_owned(), |m| m.key.clone())
    }

    /// The model of a value and kind: which of two hosts' models of one name. None where its host says nothing to tell
    /// it by.
    pub fn of_kind(&self, value: &str, kind: &Kind) -> Option<&ModelChoice> {
        if kind.version.is_none() && kind.digest.is_none() && kind.window.is_none() {
            return None;
        }
        self.models.iter().find(|m| m.value.eq_ignore_ascii_case(value) && m.kind().fits(kind))
    }

    /// The hosts (their keys) that offer value, preferred first if it does: where a new session on it can start.
    pub fn hosts_with(app: &AppState, value: &str, preferred: Option<&str>) -> Vec<String> {
        let mut out: Vec<String> = app
            .hosts
            .remotes
            .iter()
            .filter(|(_, host)| {
                host.info.as_ref().is_some_and(|info| {
                    Self::new(&host_models(info)).models.iter().any(|m| m.value.eq_ignore_ascii_case(value))
                })
            })
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(at) = preferred.and_then(|p| out.iter().position(|h| h == p)) {
            let first = out.remove(at);
            out.insert(0, first);
        }
        out
    }

    /// The choice a chat's model is: by value first, then by what it resolves to.
    pub fn find(&self, model: Option<&str>) -> Option<&ModelChoice> {
        let model = model?;
        self.models
            .iter()
            .find(|choice| choice.value.eq_ignore_ascii_case(model))
            .or_else(|| {
                if self.claude_rows.is_empty() { return None; }
                let row = self.claude_rows.get(&model.to_ascii_lowercase())
                    .or_else(|| self.claude_rows.get(&claude_version(model)?))?;
                self.models.get(*row)
            })
            .or_else(|| self.models.iter().find(|choice| choice.is(model)))
    }

    /// A model's name: as these list it, else as its id reads (unlisted_name). One another host runs for this one
    /// (agent/<member>/<its value>) goes by the name of the model itself.
    pub fn name(&self, value: &str) -> String {
        match (self.find(Some(value)), elsewhere(value)) {
            (Some(listed), _) => listed.label.clone(),
            (None, Some(inner)) => self.name(inner),
            (None, None) => unlisted_name(value),
        }
    }

    /// The model shown picked: the one chosen (None or "default": what claude's default resolves to); one the list
    /// doesn't have, by its name.
    pub fn shown(&self, chosen: Option<&str>) -> Option<ModelChoice> {
        let want = chosen
            .filter(|c| *c != "default")
            .or(self.default.as_deref())?;
        Some(
            self.find(Some(want))
                .cloned()
                .unwrap_or_else(|| ModelChoice::unlisted(want, self.name(want))),
        )
    }
}

#[derive(Deserialize)]
struct FamiliesDoc {
    #[serde(default)]
    families: Vec<FamilySpec>,
    #[serde(default)]
    programs: Vec<ProgramSpec>,
}

#[derive(Deserialize)]
struct FamilySpec {
    name: String,
    #[serde(rename = "match")]
    pattern: String,
    icon: String,
    #[serde(default)]
    names: Vec<NameSpec>,
}

/// How ids of a family read as names: as, its {n} each the match's group n.
#[derive(Deserialize)]
struct NameSpec {
    #[serde(rename = "match")]
    pattern: String,
    #[serde(rename = "as")]
    said: String,
}

#[derive(Deserialize)]
struct ProgramSpec {
    copy: String,
    program: String,
    icon: String,
}

struct Families {
    families: Vec<(String, String, Regex)>,
    /// (a whole id, how it reads), in the families' order.
    names: Vec<(Regex, String)>,
    programs: Vec<ProgramSpec>,
}

fn families() -> &'static Families {
    static FAMILIES: OnceLock<Families> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let doc: FamiliesDoc =
            serde_json::from_str(include_str!("../../../schema/icons/models/families.json"))
                .expect("families.json is valid");
        let names = doc
            .families
            .iter()
            .flat_map(|f| &f.names)
            .map(|n| (Regex::new(&format!("(?i)^(?:{})$", n.pattern)).expect("families.json's names"), n.said.clone()))
            .collect();
        let families = doc
            .families
            .into_iter()
            .filter_map(|f| {
                let pattern = Regex::new(&format!("(?i){}", f.pattern)).ok()?;
                Some((f.icon, f.name, pattern))
            })
            .collect();
        let programs = doc.programs;
        Families { families, names, programs }
    })
}

/// The program a model runs on as its value says (without the scan for MLX's downloads).
/// A host's models: its claude's (its initialize, else the catalog it last heard) and its other providers'.
pub(crate) fn host_models(info: &baude_wire::types::Info) -> Vec<RawModel> {
    let mut listed = Vec::new();
    if let Some(init) = info.init.as_ref().and_then(Option::as_ref) {
        listed.extend(models_from_init(init));
    }
    listed.extend(info.models.iter().flatten().map(RawModel::from));
    listed.extend(info.providers.iter().flatten().flat_map(|p| p.models.iter().flatten()).map(RawModel::from));
    listed
}

/// The program a model runs on, as its host decides (daemon-core sessions::program, kept the same): claude, codex,
/// antigravity, apple, or pi (a served one, ollama/ or openai/, an MLX one, or a mesh member's agent/<member>/<model>).
/// A chat can't be carried on by a model of another (its host refuses the switch).
pub fn runs_on(value: &str) -> &'static str {
    if value.is_empty() || matches!(value, "opus" | "sonnet" | "haiku" | "fable" | "default") || value.starts_with("claude-") {
        return "claude";
    }
    if let Some(rest) = value.strip_prefix("agent/")
        && let Some((member, inner)) = rest.split_once('/')
        && !member.is_empty()
        && !inner.is_empty()
    {
        return if inner == "apple" { "apple" } else { "pi" };
    }
    if value.starts_with("codex/") {
        "codex"
    } else if value.starts_with("antigravity/") {
        "antigravity"
    } else if value == "apple" {
        "apple"
    } else if ["ollama/", "openai/"].iter().any(|p| value.starts_with(p)) || value.starts_with("mlx-") {
        "pi"
    } else {
        "claude"
    }
}

pub fn program(value: &str) -> &'static str {
    if value.starts_with("codex/") {
        "codex"
    } else if value.starts_with("antigravity/") {
        "antigravity"
    } else {
        "claude"
    }
}

/// Whether a chat's agent is started again to go from one model to another: another program's, or one that runs
/// elsewhere (a local model's program serves one model).
pub fn starts_again(old: &str, new: &str) -> bool {
    program(old) != program(new) || runs_on(old) != runs_on(new) || runs_on(new) == "pi"
}

/// The family icon key of value (named label): its program's, else the first family whose
/// pattern finds a word of its name, else its value's last part; None: "Other", no icon.
pub fn family(value: &str, label: &str) -> Option<&'static str> {
    let all = families();
    if value.starts_with("codex/") {
        // Codex owns this namespace even when the name is just "Default".
        return Some("openai");
    }
    if let Some(spec) = all.programs.iter().find(|p| p.program == program(value)) {
        return Some(spec.icon.as_str());
    }
    let label = label.to_lowercase();
    let last = value
        .to_lowercase()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    let words: Vec<&str> = label.split_whitespace().collect();
    for said in [words, vec![last.as_str()]] {
        if let Some((icon, _, _)) = all
            .families
            .iter()
            .find(|(_, _, re)| said.iter().any(|s| re.is_match(s)))
        {
            return Some(icon.as_str());
        }
    }
    None
}

/// Group by the displayed family, not the artwork: Antigravity and
/// Gemini share an icon but have distinct headings and search terms.
pub fn family_label(value: &str, label: &str) -> String {
    let all = families();
    if let Some(spec) = all.programs.iter().find(|p| p.program == program(value)) {
        return crate::copy::say(&spec.copy, &[]);
    }
    family(value, label)
        .and_then(|icon| all.families.iter().find(|(key, _, _)| key == icon))
        .map(|(_, name, _)| name.clone())
        .unwrap_or_else(|| crate::copy::say("common.other", &[]))
}

/// The icon drawn beside a model.
pub fn icon(value: &str, label: &str) -> Option<String> {
    family(value, label).map(|key| format!("baude-model-{key}-symbolic"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_alias_and_an_id_read_as_names() {
        assert_eq!(["sonnet", "claude-opus-4-7", "ollama/qwen3:4b"].map(unlisted_name), ["Sonnet", "Opus 4.7", "qwen3:4b"]);
    }

    #[test]
    fn header_effort_is_always_a_supported_menu_level() {
        let mut model = ModelChoice::from_raw(&RawModel {
            value: "local/test".into(),
            supported_effort_levels: Some(vec!["low".into(), "high".into()]),
            default_effort: Some("high".into()),
            ..Default::default()
        }).unwrap();
        assert_eq!(model.shown_effort(Some("low")).as_deref(), Some("low"));
        assert_eq!(model.shown_effort(None).as_deref(), Some("high"));
        assert_eq!(model.shown_effort(Some("removed")).as_deref(), Some("high"));
        model.default_effort = None;
        assert_eq!(model.shown_effort(None).as_deref(), Some("low"));
        model.efforts.clear();
        assert_eq!(model.shown_effort(Some("low")), None);
    }

    fn ollama(value: &str, digest: Option<&str>, window: Option<i64>) -> RawModel {
        RawModel { value: value.into(), digest: digest.map(str::to_owned), window, ..RawModel::default() }
    }

    #[test]
    fn models_of_one_name_but_another_digest_are_told_apart() {
        let listed = [
            ollama("ollama/coder:latest", Some("sha256:b31e04f9aa"), Some(32768)),
            ollama("ollama/coder:latest", Some("sha256:7f22595c11"), Some(32768)),
            // (the same model again, its digest unsaid: one of them, not a third)
            ollama("ollama/coder:latest", None, Some(32768)),
            ollama("ollama/qwen3:8b", Some("sha256:aaaa"), None),
            ollama("ollama/qwen3:8b", Some("sha256:aaaa"), None),
        ];
        let choices = ModelChoices::new(&listed);
        let coder: Vec<_> = choices.models.iter().filter(|m| m.value == "ollama/coder:latest").collect();
        assert_eq!(coder.len(), 2);
        assert_eq!(coder[0].label, "coder:latest (b31e04f)");
        assert_eq!(coder[1].label, "coder:latest (7f22595)");
        assert_eq!(coder[0].key, "ollama/coder:latest@b31e04f");
        // (the same model on both: listed once, its name as it is)
        let qwen: Vec<_> = choices.models.iter().filter(|m| m.value == "ollama/qwen3:8b").collect();
        assert_eq!(qwen.len(), 1);
        assert_eq!(qwen[0].key, "ollama/qwen3:8b");
        // (what differs said: a window, where the windows differ)
        let windows = ModelChoices::new(&[ollama("m", Some("sha256:1"), Some(32768)), ollama("m", Some("sha256:2"), Some(131072))]);
        assert_eq!(windows.models[0].label, "m (32k)");
        assert_eq!(windows.models[1].label, "m (128k)");
        // (one digest, loaded with another window: the same model)
        assert_eq!(ModelChoices::new(&[ollama("m", Some("sha256:1"), Some(4096)), ollama("m", Some("sha256:1"), Some(32768))]).models.len(), 1);
    }

    #[test]
    fn apples_model_is_one_entry_where_its_version_and_window_are() {
        let apple = |version: Option<&str>, window: Option<i64>| RawModel {
            value: "apple".into(),
            display_name: Some("Apple Foundation Model".into()),
            version: version.map(str::to_owned),
            window,
            ..RawModel::default()
        };
        // (a host that doesn't say is no other model)
        let one = ModelChoices::new(&[apple(Some("3"), Some(32768)), apple(Some("3"), Some(32768)), apple(None, None)]);
        assert_eq!((one.models.len(), one.models[0].label.as_str()), (1, "Apple Foundation Model"));
        // (nor does it make one of two others, wherever it's listed)
        for listed in [[None, Some("3"), Some("4")], [Some("3"), None, Some("4")], [Some("3"), Some("4"), None]] {
            let all = ModelChoices::new(&listed.map(|v| apple(v, None)));
            let said: Vec<_> = all.models.iter().map(|m| m.key.as_str()).collect();
            assert_eq!(said, ["apple@v3", "apple@v4"]);
        }
        let near = ModelChoices::new(&[apple(None, Some(8192)), apple(None, Some(8200))]);
        assert_eq!((near.models[0].key.as_str(), near.models[1].key.as_str()), ("apple@8192", "apple@8200"));
        let versions = ModelChoices::new(&[apple(Some("3"), Some(32768)), apple(Some("4"), Some(32768))]);
        let said: Vec<_> = versions.models.iter().map(|m| (m.label.as_str(), m.key.as_str())).collect();
        assert_eq!(said, [("Apple Foundation Model (v3)", "apple@v3"), ("Apple Foundation Model (v4)", "apple@v4")]);
        let both = ModelChoices::new(&[apple(Some("3"), Some(4096)), apple(Some("4"), Some(32768))]);
        assert_eq!(both.models[0].label, "Apple Foundation Model (4k, v3)");
    }

    use super::*;

    #[test]
    fn codex_fast_is_taken_from_each_listed_model() {
        let listed: Vec<ListedModel> = serde_json::from_value(serde_json::json!([
            {"value":"codex/default","supportsFastMode":true},
            {"value":"codex/one","supportsFastMode":true},
            {"value":"codex/two","supportsFastMode":false},
            {"value":"codex/legacy"}
        ])).unwrap();
        let choices = ModelChoices::new(&listed.iter().map(RawModel::from).collect::<Vec<_>>());
        for value in ["codex/default", "codex/one", "codex/two", "codex/legacy"] {
            assert_eq!(choices.find(Some(value)).unwrap().fast, matches!(value, "codex/default" | "codex/one"));
        }
    }

    fn listed() -> Vec<RawModel> {
        vec![
            RawModel {
                value: "default".into(),
                resolved_model: Some("claude-opus-5-5".into()),
                display_name: Some("Default (recommended)".into()),
                ..RawModel::default()
            },
            RawModel {
                value: "opus".into(),
                resolved_model: Some("claude-opus-5-5".into()),
                display_name: Some("Opus 5.5".into()),
                supports_effort: Some(true),
                supported_effort_levels: Some(vec!["low".into(), "medium".into(), "high".into()]),
                supports_fast_mode: Some(true),
                ..RawModel::default()
            },
            RawModel {
                value: "claude-haiku-4-5".into(),
                resolved_model: Some("claude-haiku-4-5".into()),
                display_name: Some("Haiku 4.5".into()),
                ..RawModel::default()
            },
        ]
    }

    #[test]
    fn default_shows_what_it_resolves_to() {
        let choices = ModelChoices::new(&listed());
        let shown = choices.shown(None).unwrap();
        assert_eq!(shown.value, "opus");
        assert_eq!(choices.models.len(), 2);
        assert_eq!(shown.efforts, ["low", "medium", "high"]);
        assert!(shown.fast);
        let haiku = choices.shown(Some("claude-haiku-4-5")).unwrap();
        assert!(haiku.efforts.is_empty() && !haiku.fast);
        let unlisted = choices.shown(Some("claude-fable-5-2")).unwrap();
        assert_eq!(unlisted.label, "Fable 5.2");
        assert_eq!(unlisted.slug(), "claude-fable-5-2");
        assert_eq!(choices.find(Some("claude-opus-5-5")).unwrap().value, "opus");
    }

    #[test]
    fn aliases_match_dated_ids_without_merging_context_sizes_or_providers() {
        let wire: Vec<ListedModel> = serde_json::from_str(r#"[
            {"value":"opus","description":"Opus 5.5 · Advanced"},
            {"value":"claude-opus-5-5-20261001"},
            {"value":"opus[1m]","description":"Opus 5.5 (1M context) · Long"},
            {"value":"claude-opus-5-5[1m]"},
            {"value":"claude-opus-5-4"},
            {"value":"codex/opus","displayName":"Opus 5.5"}
        ]"#).unwrap();
        let mut listed: Vec<_> = wire.iter().map(RawModel::from).collect();
        let choices = ModelChoices::new(&listed);
        assert_eq!(choices.models.len(), 4);
        assert_eq!(choices.find(Some("claude-opus-5-5")).unwrap().value, "opus");
        assert_eq!(choices.find(Some("claude-opus-5-5[1m]")).unwrap().value, "opus[1m]");
        assert_eq!(choices.find(Some("claude-opus-5-4")).unwrap().value, "claude-opus-5-4");
        listed.reverse();
        let reversed = ModelChoices::new(&listed);
        assert_eq!(reversed.find(Some("opus")).unwrap().value, "claude-opus-5-5-20261001");
        assert_eq!(reversed.find(Some("opus[1m]")).unwrap().value, "claude-opus-5-5[1m]");
        listed.insert(0, RawModel { value: "Opus".into(), ..RawModel::default() });
        let mixed = ModelChoices::new(&listed);
        assert_eq!(mixed.find(Some("claude-opus-5-5")).unwrap().value, "Opus");
        let reloaded = ModelChoices::new(&[
            ollama("ollama/qwen", Some("digest"), Some(32768)),
            ollama("ollama/qwen", Some("digest"), Some(65536)),
        ]);
        assert_eq!(reloaded.models.len(), 1);
    }

    #[test]
    fn one_model_in_different_case_on_two_hosts_is_listed_once() {
        // (P232: the hosts' lists joined, the first host's spelling kept)
        let model = |value: &str| RawModel { value: value.into(), display_name: Some(value.into()), ..RawModel::default() };
        let choices = ModelChoices::new(&[model("ollama/Qwen3:8B"), model("ollama/qwen3:8b"), model("ollama/llama3")]);
        let values: Vec<_> = choices.models.iter().map(|m| m.value.as_str()).collect();
        assert_eq!(values, ["ollama/Qwen3:8B", "ollama/llama3"]);
        assert_eq!(choices.find(Some("OLLAMA/qwen3:8b")).unwrap().value, "ollama/Qwen3:8B");
    }

    #[test]
    fn palette_uses_schema_names_and_keeps_program_groups_distinct() {
        assert_eq!(family("codex/default", "Default"), Some("openai"));
        assert_eq!(family_label("codex/default", "Default"), "GPT");
        assert_eq!(family_label("codex/gpt-5", "GPT-5"), "GPT");
        assert_eq!(family_label("antigravity/sonnet", "Sonnet"), "Antigravity");
        assert_eq!(family_label("antigravity/gemini", "Gemini"), "Antigravity");
        assert_eq!(family_label("ollama/gemini", "Gemini"), "Gemini");
        assert_eq!(family_label("ollama/llama", "Llama"), "Llama");
        assert_eq!(family_label("ollama/deepseek", "DeepSeek"), "DeepSeek");
        assert_eq!(family_label("unknown", "Unlisted"), crate::copy::say("common.other", &[]));
    }

    #[test]
    fn a_model_no_host_lists_goes_by_the_name_its_id_reads_as() {
        for (value, name) in [
            ("claude-opus-4-7", "Opus 4.7"),
            ("claude-opus-4-7[1m]", "Opus 4.7 (1M context)"),
            ("claude-sonnet-4-20250514", "Sonnet 4"),
            ("us.anthropic.claude-haiku-4-5-20251001-v1:0", "Haiku 4.5"),
            ("claude-3-5-sonnet-20241022", "Sonnet 3.5"),
            ("opus", "Opus"),
            ("gpt-5.4-codex", "GPT 5.4 codex"),
            ("codex/gpt-5.4-codex", "GPT 5.4 codex"),
            ("codex/default", "Codex"),
            ("ollama/qwen3:4b", "qwen3:4b"),
            ("openai/desk/org/model", "org/model"),
            ("agent/studio/ollama/qwen3:4b", "qwen3:4b"),
            ("agent/studio/claude-opus-4-7", "Opus 4.7"),
            ("mystery", "mystery"),
        ] {
            assert_eq!(unlisted_name(value), name, "{value}");
        }
        assert_eq!(slug("agent/studio/ollama/qwen3:4b"), "qwen3:4b");
        assert_eq!(slug("claude-opus-4-7"), "claude-opus-4-7");
    }

    #[test]
    fn models_the_chats_host_reaches_are_offered_whether_or_not_the_app_is_connected_there() {
        let info: baude_wire::types::Info = serde_json::from_value(serde_json::json!({
            "id": "here", "providers": [{"id": "ollama", "models": [{"value": "ollama/both", "digest": "a"}]}],
            "mesh": {"members": [{"id": "studio", "providers": [{"id": "ollama", "http": true, "models": [
                {"id": "both", "value": "ollama/both", "digest": "a"}, {"id": "big", "value": "ollama/big"}
            ]}]}]}
        })).unwrap();
        let mut remote = crate::hosts::Remote::new(0, "here".into(), Default::default(), crate::hosts::FoundBy::Local);
        remote.info = Some(info);
        let mut app = AppState::default();
        app.hosts.remotes.insert("here".into(), remote);
        let values = |c: &ModelChoices| c.models.iter().map(|m| m.key.clone()).collect::<Vec<_>>();
        assert_eq!(values(&ModelChoices::offered(&app, Some("here"))), ["ollama/both", "ollama/big"]);
    }

    #[test]
    fn a_listed_model_goes_by_its_hosts_name_wherever_it_runs() {
        let mut models = listed();
        models.push(RawModel { value: "ollama/qwen3:4b".into(), display_name: Some("Qwen 3 4B".into()), ..RawModel::default() });
        let choices = ModelChoices::new(&models);
        for (value, name) in [
            ("claude-opus-5-5", "Opus 5.5"),
            ("agent/studio/ollama/qwen3:4b", "Qwen 3 4B"),
            ("claude-opus-4-1", "Opus 4.1"),
        ] {
            assert_eq!(choices.name(value), name);
            assert_eq!(name_among(value, &models), name);
        }
        assert_eq!(choices.shown(Some("agent/studio/ollama/qwen3:4b")).unwrap().label, "Qwen 3 4B");
    }

    #[test]
    fn families_by_name_then_value() {
        assert_eq!(family("opus", "Opus 5.5"), Some("claude"));
        assert_eq!(family("ollama/qwen3:8b", "qwen3:8b"), Some("qwen"));
        assert_eq!(family("antigravity/x", "X"), Some("gemini"));
        assert_eq!(family("mystery", "Mystery"), None);
    }
}

/// The digest-models scene's models: two hosts' Ollama coder:latest (one window, other digests), and qwen3:8b,
/// the same model on both (P194-1's shot).
pub fn digest_scene() -> Vec<RawModel> {
    let ollama = |value: &str, digest: &str| RawModel {
        value: value.into(),
        window: Some(32768),
        digest: Some(digest.into()),
        ..RawModel::default()
    };
    vec![
        ollama("ollama/coder:latest", "sha256:b31e04f9aa21"),
        ollama("ollama/qwen3:8b", "sha256:500a1f067a9f"),
        ollama("ollama/coder:latest", "sha256:7f22595c1170"),
        ollama("ollama/qwen3:8b", "sha256:500a1f067a9f"),
    ]
}

/// A digest's first seven characters, its "sha256:" left off: what tells apart two models only it does.
fn short_digest(digest: &str) -> String {
    digest.trim_start_matches("sha256:").chars().take(7).collect()
}

/// Models of one name that aren't the same named by what tells them apart (P187-1, P194-1): their windows and versions
/// where those differ, else their digest's start; a tag all share isn't shown. Each one's key then carries its
/// digest's start, else those tags.
fn told_apart(models: &mut [ModelChoice], at: &[usize]) {
    let differ = |f: &dyn Fn(&ModelChoice) -> Option<String>| {
        at.iter().map(|&i| f(&models[i])).collect::<BTreeSet<_>>().len() > 1
    };
    // (whole, where two would be said as the same number of k)
    let windows: BTreeSet<_> = at.iter().filter_map(|&i| models[i].window).collect();
    let whole = windows.iter().map(|w| w / 1024).collect::<BTreeSet<_>>().len() < windows.len();
    let window = |m: &ModelChoice| m.window.map(|w| if w >= 1024 && !whole { format!("{}k", w / 1024) } else { w.to_string() });
    let version = |m: &ModelChoice| m.version.as_ref().map(|v| format!("v{v}"));
    let (by_window, by_version) = (differ(&window), differ(&version));
    for &i in at {
        let m = &models[i];
        let short = m.digest.as_deref().map(short_digest);
        let tags: Vec<String> = if by_window || by_version {
            [window(m).filter(|_| by_window), version(m).filter(|_| by_version)].into_iter().flatten().collect()
        } else {
            short.clone().into_iter().collect()
        };
        let tag = tags.join(", ");
        let (label, value) = (m.label.clone(), m.value.clone());
        if let Some(by) = short.or_else(|| (!tag.is_empty()).then(|| tag.replace(", ", "-"))) {
            models[i].key = format!("{value}@{by}");
        }
        if !tag.is_empty() {
            models[i].label = format!("{label} ({tag})");
        }
    }
}
