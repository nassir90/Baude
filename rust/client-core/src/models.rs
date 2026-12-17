//! The model picker's models (windowdrafts.sync_models): Claude's own list as its initialize said it (else as the
//! host last heard it), its "default" alias dropped and the model it resolves to shown in its place; each model's
//! family (schema/icons/models/families.json: the icon drawn beside it); and its effort levels and fast mode.

use std::{collections::BTreeSet, sync::OnceLock};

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
    #[serde(default, rename = "supportsEffort")]
    pub supports_effort: Option<bool>,
    #[serde(default, rename = "supportedEffortLevels")]
    pub supported_effort_levels: Option<Vec<String>>,
    #[serde(default, rename = "defaultEffort")]
    pub default_effort: Option<String>,
    #[serde(default, rename = "supportsFastMode")]
    pub supports_fast_mode: Option<bool>,
}

impl From<&ListedModel> for RawModel {
    fn from(m: &ListedModel) -> Self {
        Self {
            value: m.value.clone(),
            resolved_model: m.resolved_model.clone(),
            display_name: m.display_name.clone(),
            supports_effort: m.supports_effort,
            supported_effort_levels: m.supported_effort_levels.clone(),
            default_effort: m.default_effort.clone().flatten(),
            supports_fast_mode: m.supports_fast_mode,
        }
    }
}

impl From<&ProviderModel> for RawModel {
    fn from(model: &ProviderModel) -> Self {
        Self {
            value: model.value.clone(),
            display_name: model.display_name.clone(),
            ..Self::default()
        }
    }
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
}

impl ModelChoice {
    fn from_raw(model: &RawModel) -> Option<Self> {
        let value = (!model.value.is_empty()).then_some(model.value.as_str())?;
        Some(Self {
            value: value.to_owned(),
            resolved: model.resolved_model.clone(),
            label: model
                .display_name
                .clone()
                .unwrap_or_else(|| value.to_owned()),
            efforts: (model.supports_effort != Some(false))
                .then(|| model.supported_effort_levels.clone())
                .flatten()
                .unwrap_or_default(),
            default_effort: model.default_effort.clone(),
            fast: model.supports_fast_mode == Some(true),
        })
    }

    /// One the list doesn't have, named by its value.
    fn unlisted(value: &str) -> Self {
        Self {
            value: value.to_owned(),
            resolved: None,
            label: value.to_owned(),
            efforts: Vec::new(),
            default_effort: None,
            fast: false,
        }
    }

    /// Whether a chat's model (its value, or the model it resolves to) is this one, as windowdrafts.py matches them.
    pub fn is(&self, model: &str) -> bool {
        self.value.eq_ignore_ascii_case(model)
            || self
                .resolved
                .as_deref()
                .is_some_and(|resolved| resolved.eq_ignore_ascii_case(model))
    }

    /// The icon drawn beside it (pickers.model_icon).
    pub fn icon(&self) -> Option<String> {
        icon(&self.value, &self.label)
    }
}

/// The models a chat offers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelChoices {
    /// In claude's order, without the "default" alias.
    pub models: Vec<ModelChoice>,
    /// The model claude's own default resolves to.
    pub default: Option<String>,
}

impl ModelChoices {
    /// listed: initialize's models ({value, displayName, resolvedModel, supportedEffortLevels, ...}).
    pub fn new(listed: &[RawModel]) -> Self {
        let mut choices = Self::default();
        let mut seen = BTreeSet::new();
        for model in listed {
            let Some(choice) = ModelChoice::from_raw(model) else {
                continue;
            };
            if choice.value == "default" {
                choices.default = choices.default.take().or(choice.resolved);
            } else if seen.insert(choice.value.to_lowercase()) {
                choices.models.push(choice);
            }
        }
        choices
    }

    /// Every model the hosts offer, preferred's first: each one's claude (its initialize, else the catalog it last
    /// heard) and its other providers'.
    pub fn offered(app: &AppState, preferred: Option<&str>) -> Self {
        let remotes = &app.hosts.remotes;
        let hosts = preferred.and_then(|id| remotes.get(id)).into_iter().chain(
            remotes
                .iter()
                .filter(|(id, _)| Some(id.as_str()) != preferred)
                .map(|(_, host)| host),
        );
        let listed: Vec<RawModel> = hosts.filter_map(|host| host.info.as_ref()).flat_map(host_models).collect();
        Self::new(&listed)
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
            .or_else(|| self.models.iter().find(|choice| choice.is(model)))
    }

    /// The model shown picked: the one chosen (None or "default": what claude's default resolves to); one the list
    /// doesn't have, by its value.
    pub fn shown(&self, chosen: Option<&str>) -> Option<ModelChoice> {
        let want = chosen
            .filter(|c| *c != "default")
            .or(self.default.as_deref())?;
        Some(
            self.find(Some(want))
                .cloned()
                .unwrap_or_else(|| ModelChoice::unlisted(want)),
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
    #[serde(rename = "match")]
    pattern: String,
    icon: String,
}

#[derive(Deserialize)]
struct ProgramSpec {
    program: String,
    icon: String,
}

struct Families {
    families: Vec<(String, Regex)>,
    programs: Vec<(String, String)>,
}

fn families() -> &'static Families {
    static FAMILIES: OnceLock<Families> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let doc: FamiliesDoc =
            serde_json::from_str(include_str!("../../../schema/icons/models/families.json"))
                .expect("families.json is valid");
        let families = doc
            .families
            .into_iter()
            .filter_map(|f| {
                let pattern = Regex::new(&format!("(?i){}", f.pattern)).ok()?;
                Some((f.icon, pattern))
            })
            .collect();
        let programs = doc
            .programs
            .into_iter()
            .map(|p| (p.program, p.icon))
            .collect();
        Families { families, programs }
    })
}

/// The program a model runs on as its value says (models.model_program, without the scan for MLX's downloads).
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

/// The family icon key of value (named label) (pickers.model_family): its program's, else the first family whose
/// pattern finds a word of its name, else its value's last part; None: "Other", no icon.
pub fn family(value: &str, label: &str) -> Option<&'static str> {
    let all = families();
    if let Some((_, icon)) = all.programs.iter().find(|(p, _)| p == program(value)) {
        return Some(icon.as_str());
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
        if let Some((icon, _)) = all
            .families
            .iter()
            .find(|(_, re)| said.iter().any(|s| re.is_match(s)))
        {
            return Some(icon.as_str());
        }
    }
    None
}

/// The icon drawn beside a model (pickers.model_icon).
pub fn icon(value: &str, label: &str) -> Option<String> {
    family(value, label).map(|key| format!("baude-model-{key}-symbolic"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(unlisted.label, "claude-fable-5-2");
        assert_eq!(choices.find(Some("claude-opus-5-5")).unwrap().value, "opus");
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
    fn families_by_name_then_value() {
        assert_eq!(family("opus", "Opus 5.5"), Some("claude"));
        assert_eq!(family("ollama/qwen3:8b", "qwen3:8b"), Some("qwen"));
        assert_eq!(family("antigravity/x", "X"), Some("gemini"));
        assert_eq!(family("mystery", "Mystery"), None);
    }
}
