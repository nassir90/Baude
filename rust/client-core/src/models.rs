//! The model picker's models (windowdrafts.sync_models): Claude's own list as its initialize said it (else as the
//! host last heard it), its "default" alias dropped and the model it resolves to shown in its place; each model's
//! family (schema/icons/models/families.json: the icon drawn beside it); and its effort levels and fast mode.

use std::{collections::BTreeSet, sync::OnceLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::state::AppState;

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
    fn new(model: &Value) -> Option<Self> {
        let value = model["value"].as_str().filter(|v| !v.is_empty())?;
        Some(Self {
            value: value.to_owned(),
            resolved: model["resolvedModel"].as_str().map(str::to_owned),
            label: model["displayName"].as_str().unwrap_or(value).to_owned(),
            efforts: (model["supportsEffort"] != false)
                .then(|| model["supportedEffortLevels"].as_array())
                .flatten()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            default_effort: model["defaultEffort"].as_str().map(str::to_owned),
            fast: model["supportsFastMode"] == true,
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
    pub fn new(listed: &[Value]) -> Self {
        let mut choices = Self::default();
        let mut seen = BTreeSet::new();
        for model in listed {
            let Some(choice) = ModelChoice::new(model) else {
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
        let mut listed = Vec::new();
        for info in hosts.filter_map(|host| host.info.as_ref()) {
            listed.extend(
                info.init
                    .as_ref()
                    .and_then(Option::as_ref)
                    .and_then(|init| init.get("models"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            listed.extend(info.models.iter().flatten().map(|model| json!(model)));
            listed.extend(
                info.providers
                    .iter()
                    .flatten()
                    .flat_map(|p| p.models.iter().flatten())
                    .map(|model| json!(model)),
            );
        }
        Self::new(&listed)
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

struct Families {
    families: Vec<(String, Regex)>,
    programs: Vec<(String, String)>,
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
                let pattern = Regex::new(&format!("(?i){}", f["match"].as_str()?)).ok()?;
                Some((f["icon"].as_str()?.to_owned(), pattern))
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
                ))
            })
            .collect();
        Families { families, programs }
    })
}

/// The program a model runs on as its value says (models.model_program, without the scan for MLX's downloads).
fn program(value: &str) -> &'static str {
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

/// A model's name where no host lists it (providers.model_name's fallback): as its id reads by families.json's names
/// (claude-opus-4-7 is "Opus 4.7"), else its name to what serves it ("qwen3:4b" for "ollama/qwen3:4b"), else its value.
pub fn display_name(value: &str) -> String {
    static NAMES: OnceLock<Vec<(Regex, String)>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let doc: Value =
            serde_json::from_str(include_str!("../../../schema/icons/models/families.json"))
                .expect("families.json is JSON");
        doc["families"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|f| f["names"].as_array().cloned().unwrap_or_default())
            .filter_map(|n| {
                let re = Regex::new(&format!("(?i)^(?:{})$", n["match"].as_str()?)).ok()?;
                Some((re, n["as"].as_str()?.to_owned()))
            })
            .collect()
    });
    for (re, said) in names {
        if let Some(m) = re.captures(value) {
            let mut out = said.clone();
            for i in (1..m.len()).rev() {
                let group = m
                    .get(i)
                    .map_or(String::new(), |g| g.as_str().replace(['-', '_'], " "));
                out = out.replace(&format!("{{{i}}}"), &group);
            }
            let mut chars = out.trim().chars();
            return chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default();
        }
    }
    if let Some(rest) = value.strip_prefix("ollama/") {
        return rest.to_owned();
    }
    if let Some(rest) = value.strip_prefix("openai/") {
        return rest.split_once('/').map_or(rest, |(_, m)| m).to_owned();
    }
    value.to_owned()
}

/// The icon drawn beside a model (pickers.model_icon).
pub fn icon(value: &str, label: &str) -> Option<String> {
    family(value, label).map(|key| format!("baude-model-{key}-symbolic"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listed() -> Vec<Value> {
        let levels = json!(["low", "medium", "high"]);
        vec![
            json!({"value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)"}),
            json!({"value": "opus", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5",
                   "supportsEffort": true, "supportedEffortLevels": levels, "supportsFastMode": true}),
            json!({"value": "claude-haiku-4-5", "resolvedModel": "claude-haiku-4-5", "displayName": "Haiku 4.5"}),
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
    fn families_by_name_then_value() {
        assert_eq!(family("opus", "Opus 5.5"), Some("claude"));
        assert_eq!(family("ollama/qwen3:8b", "qwen3:8b"), Some("qwen"));
        assert_eq!(family("antigravity/x", "X"), Some("gemini"));
        assert_eq!(family("mystery", "Mystery"), None);
    }

    #[test]
    fn names_read_from_ids() {
        assert_eq!(display_name("claude-opus-4-7"), "Opus 4.7");
        assert_eq!(display_name("ollama/qwen3:4b"), "qwen3:4b");
    }
}
