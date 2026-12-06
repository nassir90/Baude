//! The model picker's models (windowdrafts.sync_models): Claude's own list as its initialize said it (else as the
//! host last heard it), its "default" alias dropped and the model it resolves to shown in its place; each model's
//! family (schema/icons/models/families.json: the icon drawn beside it); and its effort levels and fast mode.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

/// The models a chat offers and the one shown picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelChoices {
    /// (value, name) in claude's order, without the "default" alias.
    pub models: Vec<(String, String)>,
    /// The model shown: the one chosen, or what claude's own default resolves to.
    pub shown: Option<String>,
    /// The shown model's effort levels (empty: it has none).
    pub efforts: Vec<String>,
    /// The shown model's own default effort.
    pub default_effort: Option<String>,
    /// The shown model has fast mode.
    pub fast: bool,
}

impl ModelChoices {
    /// listed: initialize's models ({value, displayName, resolvedModel, supportedEffortLevels, ...}); chosen: the
    /// model picked for the chat (None: claude's own default).
    pub fn new(listed: &[Value], chosen: Option<&str>) -> Self {
        let listed: Vec<&Value> = listed
            .iter()
            .filter(|m| m["value"].as_str().is_some_and(|v| !v.is_empty()))
            .collect();
        let default = listed.iter().find(|m| m["value"] == "default");
        let models: Vec<&Value> = listed
            .iter()
            .copied()
            .filter(|m| m["value"] != "default")
            .collect();
        let want = chosen
            .filter(|c| *c != "default")
            .or_else(|| default.and_then(|d| d["resolvedModel"].as_str()));
        let hit = want.map(|want| {
            models
                .iter()
                .find(|m| {
                    m["value"].as_str() == Some(want) || m["resolvedModel"].as_str() == Some(want)
                })
                .and_then(|m| m["value"].as_str())
                .unwrap_or(want)
                .to_owned()
        });
        let info = hit
            .as_deref()
            .and_then(|hit| models.iter().find(|m| m["value"].as_str() == Some(hit)));
        let efforts = info
            .filter(|m| m["supportsEffort"] == true)
            .and_then(|m| m["supportedEffortLevels"].as_array())
            .map(|levels| {
                levels
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let mut names: Vec<(String, String)> = models
            .iter()
            .map(|m| {
                let value = m["value"].as_str().unwrap_or_default().to_owned();
                let name = m["displayName"]
                    .as_str()
                    .map_or_else(|| value.clone(), str::to_owned);
                (value, name)
            })
            .collect();
        if let Some(hit) = &hit
            && !names.iter().any(|(v, _)| v == hit)
        {
            names.push((hit.clone(), hit.clone()));
        }
        Self {
            models: names,
            shown: hit,
            efforts,
            default_effort: info
                .and_then(|m| m["defaultEffort"].as_str())
                .map(str::to_owned),
            fast: info.is_some_and(|m| m["supportsFastMode"] == true),
        }
    }

    pub fn name(&self, value: &str) -> Option<&str> {
        self.models
            .iter()
            .find(|(v, _)| v == value)
            .map(|(_, n)| n.as_str())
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
        let choices = ModelChoices::new(&listed(), None);
        assert_eq!(choices.shown.as_deref(), Some("opus"));
        assert_eq!(choices.models.len(), 2);
        assert_eq!(choices.efforts, ["low", "medium", "high"]);
        assert!(choices.fast);
        let haiku = ModelChoices::new(&listed(), Some("claude-haiku-4-5"));
        assert!(haiku.efforts.is_empty() && !haiku.fast);
        let unlisted = ModelChoices::new(&listed(), Some("claude-fable-5-2"));
        assert_eq!(unlisted.name("claude-fable-5-2"), Some("claude-fable-5-2"));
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
