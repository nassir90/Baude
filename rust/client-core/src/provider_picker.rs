//! Where the selected chat model can run, as seen from the chat's own host.
use baude_wire::types::{Info, ProviderModel};

#[derive(Clone, Debug)]
pub struct Choice {
    pub host: String,
    pub provider: String,
    pub value: String,
    pub source: String,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Picker {
    pub choices: Vec<Choice>,
    pub picked: usize,
}

impl Picker {
    pub fn face(&self) -> String {
        let c = &self.choices[self.picked];
        crate::meta_settings::middle(&format!("{} / {}", c.host, c.provider), 24)
    }
}

fn same(a: &ProviderModel, b: &ProviderModel) -> bool {
    let identity = match (a.id.as_deref(), b.id.as_deref()) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => a.eq_ignore_ascii_case(b),
        _ => {
            a.display_name.as_ref().unwrap_or(&a.value).to_lowercase()
                == b.display_name.as_ref().unwrap_or(&b.value).to_lowercase()
        }
    };
    identity
        && !matches!((&a.version, &b.version), (Some(a),Some(b)) if a != b)
        && !matches!((&a.digest, &b.digest), (Some(a),Some(b)) if a != b)
        && (a.digest.is_some()
            || b.digest.is_some()
            || !matches!((&a.window,&b.window), (Some(a),Some(b)) if a != b))
}

fn routed_name(http: bool, m: &ProviderModel) -> &str {
    if http {
        m.id.as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&m.value)
    } else {
        &m.value
    }
}

fn name(model: &ProviderModel) -> &str {
    model
        .id
        .as_deref()
        .filter(|s| !s.is_empty())
        .or(model.display_name.as_deref())
        .unwrap_or(&model.value)
}

/// Whether the model has hosts to pick among: a served one, and Apple's own (each Mac's).
pub fn has_hosts(value: &str) -> bool {
    matches!(crate::models::runs_on(value), "pi" | "apple")
}

pub fn picker(info: &Info, host: &str, local_id: Option<&str>, value: &str) -> Option<Picker> {
    if !has_hosts(value) {
        return None;
    }
    let own = info.providers.iter().flatten().map(|p| (None, host, p));
    let remote = info
        .mesh
        .iter()
        .flat_map(|mesh| mesh.members.iter().flatten())
        .filter(|m| !m.id.is_empty())
        .flat_map(|m| {
            let label = if local_id == Some(m.id.as_str()) {
                "local"
            } else {
                m.name.as_deref().unwrap_or(&m.id)
            };
            m.providers
                .iter()
                .flatten()
                .map(move |p| (Some(m.id.as_str()), label, p))
        });
    // Build the proxy endpoint once per provider, never once per model.
    let groups: Vec<_> = own
        .chain(remote)
        .map(|(member, host, p)| {
            let http = member.is_some() && p.http == Some(true);
            let prefix = match member {
                None => String::new(),
                Some(id) if http => format!("openai/{}/", baude_wire::endpoint_id(id, &p.id)),
                Some(id) => format!("agent/{id}/"),
            };
            (prefix, http, host, p)
        })
        .collect();
    let selected = groups.iter().find_map(|(prefix, http, _, p)| {
        let key = value.strip_prefix(prefix)?;
        p.models
            .iter()
            .flatten()
            .find(|m| routed_name(*http, m) == key)
    })?;
    let mut choices = Vec::new();
    for (prefix, http, host, provider) in groups {
        let mut models = provider.models.iter().flatten();
        let Some(m) = models
            .clone()
            .find(|m| std::ptr::eq(*m, selected))
            .or_else(|| models.find(|m| same(m, selected)))
        else {
            continue;
        };
        let value = format!("{prefix}{}", routed_name(http, m));
        if choices.iter().any(|c: &Choice| c.value == value) {
            continue;
        }
        choices.push(Choice {
            host: host.into(),
            source: m.value.clone(),
            provider: provider.name.clone().unwrap_or_else(|| provider.id.clone()),
            label: m.display_name.clone().unwrap_or_else(|| name(m).into()),
            value,
        });
    }
    let picked = choices.iter().position(|c| c.value == value)?;
    Some(Picker { choices, picked })
}

/// A model on two hosts, for a scene; apple: Apple's own.
pub fn sample(apple: bool) -> Picker {
    let choices = if apple {
        [("local", "Apple", "apple"), ("Studio", "Apple", "agent/studio/apple")]
    } else {
        [("local", "Ollama", "ollama/sample"), ("Studio", "MLX", "agent/studio/sample")]
    }
    .map(|(h, p, v)| Choice {
        host: h.into(),
        provider: p.into(),
        source: v.into(),
        value: v.into(),
        label: if apple { "Apple Foundation Model" } else { "Sample" }.into(),
    });
    Picker {
        choices: choices.into(),
        picked: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_uses_reported_versions_and_windows_and_falls_back_to_display_names() {
        let a = ProviderModel {
            id: Some("repo".into()),
            display_name: Some("Sample".into()),
            version: Some("1".into()),
            window: Some(4096.into()),
            ..Default::default()
        };
        let mut b = a.clone();
        b.id = None;
        assert!(same(&a, &b));
        b.window = Some(8192.into());
        assert!(!same(&a, &b));
        b.digest = Some("abc".into());
        assert!(same(&a, &b));
        b.version = Some("2".into());
        assert!(!same(&a, &b));
    }

    #[test]
    fn one_catalogue_row_can_switch_between_two_hosts_and_back() {
        use crate::models::{ModelChoices, RawModel};
        let model = serde_json::json!({"id":"sample","value":"ollama/sample","digest":"same"});
        let info: Info = serde_json::from_value(serde_json::json!({
            "id":"here","providers":[{"id":"ollama","models":[model]}],
            "mesh":{"members":[{"id":"remote","name":"Studio","providers":[
                {"id":"ollama","models":[model]}
            ]}]}
        })).unwrap();
        let local = picker(&info, "local", None, "ollama/sample").unwrap();
        let rows: Vec<_> = local.choices.iter().map(|choice| RawModel {
            value: choice.source.clone(), ..Default::default()
        }).collect();
        assert_eq!(ModelChoices::new(&rows).models.len(), 1);
        assert_eq!(local.choices.len(), 2);
        let remote = picker(&info, "local", None, &local.choices[1].value).unwrap();
        assert_eq!(remote.choices[remote.picked].host, "Studio");
        assert_eq!(remote.choices[0].value, "ollama/sample");
        assert_eq!(remote.choices[1].value, "agent/remote/ollama/sample");
    }

    #[test]
    fn chat_stays_on_its_host_while_its_model_uses_a_remote_provider() {
        let info: Info = serde_json::from_value(serde_json::json!({
            "id":"here","providers":[{"id":"ollama","name":"Ollama","models":[{"id":"sample","value":"ollama/sample","digest":"a"}]}],
            "mesh":{"members":[{"id":"studio","name":"Studio","providers":[
                {"id":"mlx","http":true,"models":[{"id":"sample","value":"mlx-sample"}]},
                {"id":"other","models":[{"id":"sample","value":"other","digest":"b"}]},
                {"id":"agent","models":[{"id":"sample","value":"ollama/sample"}]}
            ]}]}
        })).unwrap();
        let found = picker(&info, "local", None, "ollama/sample").unwrap();
        assert_eq!(found.face(), "local / Ollama");
        assert_eq!(found.choices.len(), 3);
        assert_eq!(found.choices[1].value, "openai/mesh-studio-mlx/sample");
        assert_eq!(found.choices[2].value, "agent/studio/ollama/sample");
        assert_eq!(
            picker(&info, "local", None, &found.choices[1].value)
                .unwrap()
                .picked,
            1
        );
        assert!(picker(&info, "local", None, "opus").is_none());
    }

    #[test]
    fn apples_model_lists_the_hosts_that_have_it() {
        let apple = |version: &str| serde_json::json!({"id":"apple","name":"Apple","models":[
            {"value":"apple","displayName":"Apple Foundation Model","version":version}]});
        let info = |others: serde_json::Value| -> Info {
            serde_json::from_value(serde_json::json!({"id":"here","providers":[apple("3")],"mesh":{"members":others}})).unwrap()
        };
        // (on its own: one choice, which the header shows greyed)
        let alone = picker(&info(serde_json::json!([])), "local", None, "apple").unwrap();
        assert_eq!((alone.choices.len(), alone.face().as_str()), (1, "local / Apple"));
        let several = info(serde_json::json!([
            {"id":"studio","name":"Studio","providers":[apple("3")]},
            {"id":"older","name":"Older","providers":[apple("2")]}
        ]));
        let found = picker(&several, "local", None, "apple").unwrap();
        let values: Vec<_> = found.choices.iter().map(|c| (c.host.as_str(), c.value.as_str())).collect();
        assert_eq!(values, [("local", "apple"), ("Studio", "agent/studio/apple")]);
        assert_eq!(picker(&several, "local", None, "agent/studio/apple").unwrap().picked, 1);
    }
}
